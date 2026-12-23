//! Command line: `mcp`, `setup`, `uninstall`, `doctor`, `store`, `search`, `list`, `restore`,
//! `purge`, `export`, `import` and `context`.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::Utc;
use clap::{Parser, Subcommand};
use serde_json::{json, Value};

use crate::domain::error::MemoryError;
use crate::domain::models::{Kind, Status, GLOBAL_PROJECT};
use crate::infrastructure::agents::{configure, restart_note, Agent, RemovalOutcome, SetupOutcome};
use crate::infrastructure::doctor::{passed, run_checks, Level};
use crate::infrastructure::hooks::{
    hook_command, install_instructions, install_session_hook, HookOutcome, InstructionOutcome,
};
use crate::infrastructure::models::{
    download_models, FastEmbedder, FastReranker, EMBEDDING_DIMENSION, EMBEDDING_MODEL_ID,
};
use crate::infrastructure::paths::{data_dir, db_path, models_dir};
use crate::infrastructure::store::{ListFilter, Store};
use crate::infrastructure::uninstall::{delete_data, uninstall_agent};
use crate::mcp::{run_stdio, McpServer};
use crate::services::context::{cwd_from_hook_input, render_context, CONTEXT_BUDGET};
use crate::services::memory_service::{MemoryService, NewMemory, SearchFilter, StoreOutcome};
use crate::services::project::{label_scope, resolve_project, PROJECT_ENV};
use crate::services::ranking::SearchConfig;
use crate::services::transfer::{
    export, import, parse_export, ExportFile, EXPORT_FORMAT, EXPORT_VERSION,
};

#[derive(Parser)]
#[command(
    name = "memory-tool",
    version,
    about = "Memoria local para agentes de código"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Serve MCP over stdio (never downloads models)
    Mcp,
    /// Download the models and configure an agent to use this binary
    Setup {
        #[arg(value_enum)]
        agent: Agent,
    },
    /// Undo setup: remove the MCP server, the start hook and the instructions
    /// from one agent, or from all of them when no agent is given
    Uninstall {
        #[arg(value_enum)]
        agent: Option<Agent>,
        /// Also delete the memories and the models (only without an agent)
        #[arg(long, conflicts_with = "agent")]
        delete_data: bool,
    },
    /// Check the installation (creates the data folder and database if missing;
    /// downloads models only with --download)
    Doctor {
        /// Download the models if they are missing
        #[arg(long)]
        download: bool,
    },
    /// Store a memory
    Store {
        text: String,
        #[arg(long)]
        project: Option<String>,
        /// Store it for every project instead of this one
        #[arg(long, conflicts_with = "project")]
        global: bool,
        /// Metadata as a JSON object
        #[arg(long)]
        metadata: Option<String>,
        /// Memory type: project, decision, gotcha, command or preference
        #[arg(long)]
        kind: Option<String>,
        /// Store even if a very similar memory exists
        #[arg(long)]
        force: bool,
        /// Id of the active memory this one replaces (kept as history)
        #[arg(long)]
        supersedes: Option<String>,
        /// The memory records an alternative that was turned down
        #[arg(long)]
        rejected: bool,
    },
    /// Search memories
    Search {
        query: String,
        #[arg(long)]
        project: Option<String>,
        /// Search only the global memories (a project search already includes them)
        #[arg(long, conflicts_with = "project")]
        global: bool,
        #[arg(long, default_value_t = 10)]
        limit: usize,
        /// Only memories of this type
        #[arg(long)]
        kind: Option<String>,
        /// Also search memories that were replaced by a newer one
        #[arg(long)]
        include_superseded: bool,
    },
    /// List memories (no models needed)
    List {
        #[arg(long, conflicts_with = "all")]
        project: Option<String>,
        /// All projects
        #[arg(long)]
        all: bool,
        /// Only the global memories
        #[arg(long, conflicts_with_all = ["project", "all"])]
        global: bool,
        #[arg(long)]
        kind: Option<String>,
        #[arg(long, default_value_t = 20)]
        limit: usize,
        /// active (default), superseded (replaced) or deleted (the trash)
        #[arg(long)]
        status: Option<String>,
    },
    /// Bring a memory back from the trash, or make a replaced one active again
    /// (no models needed)
    Restore {
        /// Id of the memory, or its first 8 characters
        id: String,
    },
    /// Empty the trash now instead of waiting 30 days (no models needed)
    Purge,
    /// Export memories to a JSON file (no models needed)
    Export {
        file: PathBuf,
        #[arg(long)]
        project: Option<String>,
    },
    /// Import memories from a JSON file (needs the models; never downloads)
    Import { file: PathBuf },
    /// Print the project memories as session-start context (no models; never fails)
    Context {
        #[arg(long)]
        project: Option<String>,
    },
}

pub fn build_service(data_dir: &Path, allow_download: bool) -> Result<MemoryService, MemoryError> {
    let store = Store::open(&db_path(data_dir), EMBEDDING_MODEL_ID, EMBEDDING_DIMENSION)?;
    let models = models_dir(data_dir);
    Ok(MemoryService::new(
        store,
        Box::new(FastEmbedder::new(models.clone(), allow_download)),
        Some(Box::new(FastReranker::new(models, allow_download))),
        SearchConfig::default(),
    ))
}

fn io_err(e: impl std::fmt::Display) -> MemoryError {
    MemoryError::Config(e.to_string())
}

fn home_dir() -> Result<PathBuf, MemoryError> {
    dirs::home_dir().ok_or_else(|| io_err("no se pudo determinar la carpeta personal"))
}

fn env_project() -> Option<String> {
    std::env::var(PROJECT_ENV).ok()
}

fn print_json(value: &Value) -> Result<(), MemoryError> {
    let text = serde_json::to_string_pretty(value).map_err(io_err)?;
    println!("{text}");
    Ok(())
}

pub fn run() -> Result<(), MemoryError> {
    let command = Cli::parse().command;
    if let Command::Context { project } = command {
        run_context(project.as_deref());
    }
    match command {
        Command::Mcp => run_mcp(),
        Command::Setup { agent } => run_setup(agent),
        Command::Uninstall { agent, delete_data } => run_uninstall(agent, delete_data),
        Command::Doctor { download } => run_doctor(download),
        Command::Store {
            text,
            project,
            global,
            metadata,
            kind,
            force,
            supersedes,
            rejected,
        } => run_store(
            &text,
            Target {
                project: project.as_deref(),
                global,
            },
            metadata.as_deref(),
            kind.as_deref(),
            force,
            supersedes.as_deref(),
            rejected,
        ),
        Command::Search {
            query,
            project,
            global,
            limit,
            kind,
            include_superseded,
        } => run_search(
            &query,
            Target {
                project: project.as_deref(),
                global,
            },
            limit,
            kind.as_deref(),
            include_superseded,
        ),
        Command::List {
            project,
            all,
            global,
            kind,
            limit,
            status,
        } => run_list(
            Target {
                project: project.as_deref(),
                global,
            },
            all,
            kind.as_deref(),
            limit,
            status.as_deref(),
        ),
        Command::Restore { id } => run_restore(&id),
        Command::Purge => run_purge(),
        Command::Export { file, project } => run_export(&file, project.as_deref()),
        Command::Import { file } => run_import(&file),
        Command::Context { .. } => Ok(()),
    }
}

fn run_mcp() -> Result<(), MemoryError> {
    let cwd = std::env::current_dir().map_err(io_err)?;
    let service = data_dir().and_then(|dir| build_service(&dir, false));
    let server = McpServer::new(service, cwd, env_project());
    run_stdio(server, std::io::stdin().lock(), std::io::stdout().lock()).map_err(io_err)
}

fn run_setup(agent: Agent) -> Result<(), MemoryError> {
    let dir = data_dir()?;
    eprintln!("Descargando modelos en {} ...", models_dir(&dir).display());
    download_models(&models_dir(&dir))?;
    let exe = std::env::current_exe().map_err(io_err)?;
    let home = home_dir()?;
    let SetupOutcome::Configured(detail) = configure(agent, &exe, &home)?;
    println!("Configurado: {detail}");
    let path_var = std::env::var_os("PATH").unwrap_or_default();
    let mut failed = false;
    match install_session_hook(agent, &exe, &home, &path_var) {
        Ok(HookOutcome::Installed(msg) | HookOutcome::Unchanged(msg)) => {
            println!("{msg}");
            if matches!(agent, Agent::Codex) {
                println!("Codex pedirá aprobar el hook la primera vez: ábrelo y usa /hooks.");
            }
        }
        Ok(HookOutcome::ManualSteps(text)) => println!("{text}"),
        Err(e) => {
            eprintln!("No se pudo instalar el hook de inicio: {e}");
            failed = true;
        }
    }
    if !hook_command(&exe, &path_var).starts_with("memory-tool ") {
        println!(
            "El ejecutable no está en el PATH: el hook usa la ruta completa y puede no \
             funcionar si el agente lo lanza con PowerShell. Instálalo con \"cargo install \
             --path . --locked\" para que quede en el PATH."
        );
    }
    match install_instructions(agent, &home) {
        Ok(
            InstructionOutcome::Written(msg)
            | InstructionOutcome::Unchanged(msg)
            | InstructionOutcome::LeftAlone(msg),
        ) => println!("{msg}"),
        Err(e) => {
            eprintln!("No se pudieron instalar las instrucciones: {e}");
            failed = true;
        }
    }
    println!("{}", restart_note(agent));
    if failed {
        return Err(MemoryError::Config(
            "setup terminó con errores en el hook o las instrucciones".into(),
        ));
    }
    Ok(())
}

const ALL_AGENTS: [Agent; 3] = [Agent::ClaudeCode, Agent::Codex, Agent::Kiro];

fn agent_name(agent: Agent) -> String {
    use clap::ValueEnum;
    agent
        .to_possible_value()
        .map(|value| value.get_name().to_string())
        .unwrap_or_default()
}

/// Folders of the Hugging Face cache that hold the models when `HF_HOME` is set.
const HF_MODEL_FOLDERS: &str = "models--Xenova--multilingual-e5-small, \
     models--intfloat--multilingual-e5-small y models--jinaai--jina-reranker-v2-base-multilingual";

fn run_uninstall(agent: Option<Agent>, delete_data_too: bool) -> Result<(), MemoryError> {
    let home = home_dir()?;
    let path_var = std::env::var_os("PATH").unwrap_or_default();
    let agents = agent.map_or_else(|| ALL_AGENTS.to_vec(), |one| vec![one]);
    let mut failed = false;
    for agent in agents {
        println!("{}:", agent_name(agent));
        for step in uninstall_agent(agent, &home, &path_var) {
            match step {
                Ok(
                    RemovalOutcome::Removed(msg)
                    | RemovalOutcome::NotPresent(msg)
                    | RemovalOutcome::LeftAlone(msg)
                    | RemovalOutcome::ManualSteps(msg),
                ) => println!("  {}", msg.replace('\n', "\n  ")),
                Err(e) => {
                    eprintln!("  error: {e}");
                    failed = true;
                }
            }
        }
    }
    let dir = data_dir()?;
    if delete_data_too {
        match delete_data(&dir) {
            Ok(removed) if removed.is_empty() => println!("No había datos en {}.", dir.display()),
            Ok(removed) => {
                for path in removed {
                    println!("Borrado: {}", path.display());
                }
            }
            Err(e) => {
                eprintln!("error: {e}");
                failed = true;
            }
        }
        if let Ok(hf) = std::env::var("HF_HOME") {
            println!(
                "Los modelos están en la caché de Hugging Face ({hf}) y no se tocan. Si quieres \
                 borrarlos, quita solo sus carpetas: {HF_MODEL_FOLDERS}."
            );
        }
    } else if agent.is_none() {
        println!(
            "Tus memorias y los modelos siguen en {}. Para borrarlos: \
             \"memory-tool uninstall --delete-data\".",
            dir.display()
        );
    }
    println!("Reinicia los agentes abiertos para que dejen de usar memory-tool.");
    if agent.is_none() {
        let exe = std::env::current_exe().map_err(io_err)?;
        println!(
            "El binario sigue instalado: borra {} (o ejecuta \"cargo uninstall memory-tool\" \
             si lo instalaste con cargo).",
            exe.display()
        );
        println!(
            "Las copias .bak que dejó setup siguen junto a cada archivo; bórralas cuando no \
             las necesites."
        );
    }
    if failed {
        return Err(MemoryError::Config(
            "uninstall terminó con errores; lo que no dio error sí se quitó".into(),
        ));
    }
    Ok(())
}

fn run_doctor(download: bool) -> Result<(), MemoryError> {
    let dir = data_dir()?;
    if download {
        download_models(&models_dir(&dir))?;
    }
    let exe = std::env::current_exe().map_err(io_err)?;
    let cwd = std::env::current_dir().map_err(io_err)?;
    let checks = run_checks(&dir, &exe, &home_dir()?, &cwd);
    let mut stdout = std::io::stdout().lock();
    for check in &checks {
        let status = match check.level {
            Level::Ok => "OK",
            Level::Warn => "AVISO",
            Level::Fail => "FALLA",
        };
        writeln!(stdout, "[{status}] {}: {}", check.name, check.detail).map_err(io_err)?;
        if let (Level::Warn | Level::Fail, Some(fix)) = (check.level, &check.fix) {
            writeln!(stdout, "       arreglo: {fix}").map_err(io_err)?;
        }
    }
    if passed(&checks) {
        Ok(())
    } else {
        Err(MemoryError::Config("doctor encontró problemas".into()))
    }
}

fn parse_kind(kind: Option<&str>) -> Result<Option<Kind>, MemoryError> {
    kind.map(Kind::parse).transpose()
}

/// The project a command works on: the global one with `--global`,
/// otherwise the one given with `--project` or inferred.
#[derive(Clone, Copy)]
struct Target<'a> {
    project: Option<&'a str>,
    global: bool,
}

impl Target<'_> {
    fn resolve(self) -> Result<String, MemoryError> {
        if self.global {
            return Ok(GLOBAL_PROJECT.to_string());
        }
        let cwd = std::env::current_dir().map_err(io_err)?;
        resolve_project(self.project, env_project().as_deref(), &cwd)
    }
}

/// Memories as JSON, the global ones labelled `scope: "global"`.
fn memories_json<T: serde::Serialize>(value: &T) -> Result<Value, MemoryError> {
    let mut json = serde_json::to_value(value).map_err(io_err)?;
    label_scope(&mut json);
    Ok(json)
}

fn run_store(
    text: &str,
    target: Target<'_>,
    metadata: Option<&str>,
    kind: Option<&str>,
    force: bool,
    supersedes: Option<&str>,
    rejected: bool,
) -> Result<(), MemoryError> {
    let kind = parse_kind(kind)?.unwrap_or_default();
    let metadata = metadata
        .map(|raw| {
            serde_json::from_str::<Value>(raw)
                .map_err(|e| MemoryError::InvalidInput(format!("metadata no es JSON válido: {e}")))
        })
        .transpose()?;
    let project = target.resolve()?;
    let mut service = build_service(&data_dir()?, false)?;
    let outcome = service.store(NewMemory {
        project_id: &project,
        content: text,
        kind,
        metadata,
        force,
        supersedes,
        rejected,
    })?;
    match outcome {
        StoreOutcome::Stored(memory) => print_json(&memories_json(&memory)?),
        StoreOutcome::Duplicate(duplicate) => {
            println!(
                "No se guardó: ya existe una memoria muy parecida ({}, similitud {:.2}):",
                duplicate.memory.id, duplicate.similarity
            );
            println!("{}", duplicate.memory.content);
            Ok(())
        }
    }
}

fn run_search(
    query: &str,
    target: Target<'_>,
    limit: usize,
    kind: Option<&str>,
    include_superseded: bool,
) -> Result<(), MemoryError> {
    let kind = parse_kind(kind)?;
    let project = target.resolve()?;
    let service = build_service(&data_dir()?, false)?;
    let hits = service.search(
        &project,
        query,
        limit,
        &SearchFilter {
            kind,
            include_superseded,
            ..Default::default()
        },
    )?;
    print_json(&json!({
        "project_id": project,
        "results": memories_json(&hits)?,
    }))
}

const BUSY_TIMEOUT: Duration = Duration::from_secs(5);
const LIST_LINE_MAX: usize = 100;

fn first_line_truncated(content: &str) -> String {
    let line = content.lines().next().unwrap_or("");
    let mut chars = line.chars();
    let head: String = chars.by_ref().take(LIST_LINE_MAX).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

fn run_list(
    target: Target<'_>,
    all: bool,
    kind: Option<&str>,
    limit: usize,
    status: Option<&str>,
) -> Result<(), MemoryError> {
    let kind = parse_kind(kind)?;
    let statuses = status.map(Status::parse).transpose()?.into_iter().collect();
    let Some(store) = Store::open_existing(&db_path(&data_dir()?), BUSY_TIMEOUT)? else {
        println!("No hay memorias.");
        return Ok(());
    };
    let project_id = if all { None } else { Some(target.resolve()?) };
    let memories = store.list_memories(&ListFilter {
        project_id,
        kind,
        limit: Some(limit),
        statuses,
    })?;
    if memories.is_empty() {
        println!("No hay memorias.");
        return Ok(());
    }
    for m in &memories {
        let id: String = m.id.chars().take(8).collect();
        let date: String = m.updated_at.chars().take(10).collect();
        let project_col = if all {
            format!("{}  ", m.project_id)
        } else {
            String::new()
        };
        println!(
            "{id}  {date}  {}  {project_col}{}",
            m.kind.as_str(),
            first_line_truncated(&m.content)
        );
    }
    Ok(())
}

fn run_restore(id: &str) -> Result<(), MemoryError> {
    let missing = || MemoryError::InvalidInput(format!("no existe la memoria {id}"));
    let mut store =
        Store::open_existing(&db_path(&data_dir()?), BUSY_TIMEOUT)?.ok_or_else(missing)?;
    let full = store.resolve_id(id)?.ok_or_else(missing)?;
    let mut memory = store.get_memory(&full)?.ok_or_else(missing)?;
    if memory.status == Status::Active {
        println!("La memoria {full} ya está vigente.");
        return Ok(());
    }
    memory.status = Status::Active;
    memory.superseded_by = None;
    memory.deleted_at = None;
    store.update_memory(&memory, None)?;
    println!("Restaurada: {full}");
    Ok(())
}

/// A cutoff later than any `deleted_at`, so the whole trash is purged.
const PURGE_EVERYTHING: &str = "9999-12-31T23:59:59+00:00";

fn run_purge() -> Result<(), MemoryError> {
    let purged = match Store::open_existing(&db_path(&data_dir()?), BUSY_TIMEOUT)? {
        Some(mut store) => store.purge_deleted(PURGE_EVERYTHING)?,
        None => 0,
    };
    println!("Papelera vaciada: {purged} memorias borradas.");
    Ok(())
}

fn run_export(file: &Path, project: Option<&str>) -> Result<(), MemoryError> {
    let exported = match Store::open_existing(&db_path(&data_dir()?), BUSY_TIMEOUT)? {
        Some(store) => export(&store, project)?,
        None => ExportFile {
            format: EXPORT_FORMAT.to_string(),
            version: EXPORT_VERSION,
            exported_at: Utc::now().to_rfc3339(),
            memories: Vec::new(),
        },
    };
    let text = serde_json::to_string_pretty(&exported).map_err(io_err)?;
    std::fs::write(file, text).map_err(|e| io_err(format!("{}: {e}", file.display())))?;
    println!(
        "exportadas {} memorias a {}",
        exported.memories.len(),
        file.display()
    );
    Ok(())
}

fn run_import(file: &Path) -> Result<(), MemoryError> {
    let text = std::fs::read_to_string(file)
        .map_err(|e| MemoryError::InvalidInput(format!("{}: {e}", file.display())))?;
    let parsed = parse_export(&text)?;
    let mut service = build_service(&data_dir()?, false)?;
    let report = import(&mut service, parsed)?;
    println!(
        "importadas {}, omitidas {}",
        report.imported, report.skipped
    );
    Ok(())
}

/// Reads a hook's stdin (if piped) and returns its `cwd`, waiting at most 300 ms.
/// The reader thread is detached: `run_context` exits the process afterwards.
fn stdin_cwd() -> Option<PathBuf> {
    use std::io::{IsTerminal, Read};
    if std::io::stdin().is_terminal() {
        return None;
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let spawned = std::thread::Builder::new().spawn(move || {
        let mut buf = Vec::new();
        let mut stdin = std::io::stdin().lock();
        let mut chunk = [0_u8; 4096];
        loop {
            match stdin.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    buf.extend_from_slice(&chunk[..n]);
                    // A hook sends one small JSON object; stop as soon as it parses.
                    if cwd_from_hook_input(&String::from_utf8_lossy(&buf)).is_some() {
                        break;
                    }
                }
            }
        }
        let _ = tx.send(String::from_utf8_lossy(&buf).into_owned());
    });
    spawned.ok()?;
    let input = rx.recv_timeout(Duration::from_millis(300)).ok()?;
    cwd_from_hook_input(&input)
}

fn context_text(project: Option<&str>) -> Result<String, MemoryError> {
    let current = std::env::current_dir().map_err(io_err)?;
    let project_id = if project.is_some() {
        resolve_project(project, None, &current)
    } else {
        let from_stdin = stdin_cwd().and_then(|cwd| resolve_project(None, None, &cwd).ok());
        match from_stdin {
            Some(id) => Ok(id),
            None => resolve_project(None, env_project().as_deref(), &current),
        }
    };
    let Ok(project_id) = project_id else {
        return Ok(String::new());
    };
    let Some(store) = Store::open_existing(&db_path(&data_dir()?), Duration::from_secs(1))? else {
        return Ok(String::new());
    };
    let active_of = |project: &str| {
        store.list_memories(&ListFilter {
            project_id: Some(project.to_string()),
            kind: None,
            limit: None,
            ..Default::default()
        })
    };
    let memories = active_of(&project_id)?;
    let global = if project_id == GLOBAL_PROJECT {
        Vec::new()
    } else {
        active_of(GLOBAL_PROJECT)?
    };
    Ok(render_context(
        &project_id,
        &memories,
        &global,
        CONTEXT_BUDGET,
    ))
}

/// Never fails and never blocks: errors go to stderr, stdout stays empty, exit code 0.
fn run_context(project: Option<&str>) -> ! {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| context_text(project)));
    match result {
        Ok(Ok(text)) => {
            let mut out = std::io::stdout().lock();
            let _ = out.write_all(text.as_bytes());
            let _ = out.flush();
        }
        Ok(Err(e)) => {
            let _ = writeln!(std::io::stderr(), "memory-tool context: {e}");
        }
        Err(_) => {
            let _ = writeln!(std::io::stderr(), "memory-tool context: internal error");
        }
    }
    let _ = std::io::stderr().flush();
    exit_now()
}

/// Ends the process without waiting for the detached stdin reader.
/// On Windows `ExitProcess` can block while another thread sits in a
/// synchronous read of an open pipe, so terminate the process directly.
fn exit_now() -> ! {
    #[cfg(windows)]
    {
        extern "system" {
            fn GetCurrentProcess() -> isize;
            fn TerminateProcess(process: isize, exit_code: u32) -> i32;
        }
        // SAFETY: both are plain kernel32 calls on the current process pseudo-handle.
        unsafe {
            TerminateProcess(GetCurrentProcess(), 0);
        }
    }
    std::process::exit(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Option<Command> {
        let argv = std::iter::once("memory-tool").chain(args.iter().copied());
        Cli::try_parse_from(argv).ok().map(|cli| cli.command)
    }

    #[test]
    fn uninstall_defaults_to_every_agent_and_keeps_the_data() {
        assert!(matches!(
            parse(&["uninstall"]),
            Some(Command::Uninstall {
                agent: None,
                delete_data: false
            })
        ));
    }

    #[test]
    fn uninstall_accepts_one_agent() {
        assert!(matches!(
            parse(&["uninstall", "codex"]),
            Some(Command::Uninstall {
                agent: Some(Agent::Codex),
                delete_data: false
            })
        ));
        assert!(parse(&["uninstall", "nope"]).is_none());
    }

    #[test]
    fn deleting_the_data_is_explicit_and_only_for_a_full_uninstall() {
        assert!(matches!(
            parse(&["uninstall", "--delete-data"]),
            Some(Command::Uninstall {
                agent: None,
                delete_data: true
            })
        ));
        assert!(parse(&["uninstall", "codex", "--delete-data"]).is_none());
        assert!(parse(&["uninstall", "--delete-data", "kiro"]).is_none());
    }

    #[test]
    fn store_takes_the_memory_it_replaces_and_the_rejected_flag() {
        match parse(&["store", "texto", "--supersedes", "abcd1234", "--rejected"]) {
            Some(Command::Store {
                supersedes,
                rejected,
                ..
            }) => {
                assert_eq!(supersedes.as_deref(), Some("abcd1234"));
                assert!(rejected);
            }
            _ => panic!("store debía aceptarse"),
        }
        assert!(matches!(
            parse(&["store", "texto"]),
            Some(Command::Store {
                supersedes: None,
                rejected: false,
                ..
            })
        ));
    }

    #[test]
    fn search_history_is_opt_in() {
        assert!(matches!(
            parse(&["search", "cola"]),
            Some(Command::Search {
                include_superseded: false,
                ..
            })
        ));
        assert!(matches!(
            parse(&["search", "cola", "--include-superseded"]),
            Some(Command::Search {
                include_superseded: true,
                ..
            })
        ));
    }

    #[test]
    fn global_replaces_the_project_in_store_search_and_list() {
        assert!(matches!(
            parse(&["store", "texto", "--global"]),
            Some(Command::Store { global: true, .. })
        ));
        assert!(matches!(
            parse(&["store", "texto"]),
            Some(Command::Store { global: false, .. })
        ));
        assert!(matches!(
            parse(&["search", "cola", "--global"]),
            Some(Command::Search { global: true, .. })
        ));
        assert!(matches!(
            parse(&["list", "--global"]),
            Some(Command::List { global: true, .. })
        ));
        for args in [
            ["store", "texto", "--global", "--project", "x"],
            ["search", "cola", "--global", "--project", "x"],
        ] {
            assert!(parse(&args).is_none(), "{args:?}");
        }
        assert!(parse(&["list", "--global", "--project", "x"]).is_none());
        assert!(parse(&["list", "--global", "--all"]).is_none());
    }

    #[test]
    fn restore_needs_an_id_and_purge_takes_none() {
        assert!(matches!(
            parse(&["restore", "abcd1234"]),
            Some(Command::Restore { id }) if id == "abcd1234"
        ));
        assert!(parse(&["restore"]).is_none());
        assert!(matches!(parse(&["purge"]), Some(Command::Purge)));
        assert!(parse(&["purge", "abcd1234"]).is_none());
    }

    #[test]
    fn every_agent_has_a_name() {
        let names: Vec<String> = ALL_AGENTS.into_iter().map(agent_name).collect();
        assert_eq!(names, ["claude-code", "codex", "kiro"]);
    }
}

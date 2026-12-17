//! Command line: `mcp`, `setup`, `doctor`, `store` and `search`.

use std::io::Write;
use std::path::{Path, PathBuf};

use clap::{Parser, Subcommand};
use serde_json::{json, Value};

use crate::domain::error::MemoryError;
use crate::domain::models::Kind;
use crate::infrastructure::agents::{configure, restart_note, Agent, SetupOutcome};
use crate::infrastructure::doctor::{passed, run_checks, Level};
use crate::infrastructure::models::{
    download_models, FastEmbedder, FastReranker, EMBEDDING_DIMENSION, EMBEDDING_MODEL_ID,
};
use crate::infrastructure::paths::{data_dir, db_path, models_dir};
use crate::infrastructure::store::Store;
use crate::mcp::{run_stdio, McpServer};
use crate::services::memory_service::{MemoryService, NewMemory, SearchFilter, StoreOutcome};
use crate::services::project::{resolve_project, PROJECT_ENV};
use crate::services::ranking::SearchConfig;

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
        /// Metadata as a JSON object
        #[arg(long)]
        metadata: Option<String>,
    },
    /// Search memories
    Search {
        query: String,
        #[arg(long)]
        project: Option<String>,
        #[arg(long, default_value_t = 10)]
        limit: usize,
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
    match Cli::parse().command {
        Command::Mcp => run_mcp(),
        Command::Setup { agent } => run_setup(agent),
        Command::Doctor { download } => run_doctor(download),
        Command::Store {
            text,
            project,
            metadata,
        } => run_store(&text, project.as_deref(), metadata.as_deref()),
        Command::Search {
            query,
            project,
            limit,
        } => run_search(&query, project.as_deref(), limit),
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
    let SetupOutcome::Configured(detail) = configure(agent, &exe, &home_dir()?)?;
    println!("Configurado: {detail}");
    println!("{}", restart_note(agent));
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

fn run_store(text: &str, project: Option<&str>, metadata: Option<&str>) -> Result<(), MemoryError> {
    let metadata = metadata
        .map(|raw| {
            serde_json::from_str::<Value>(raw)
                .map_err(|e| MemoryError::InvalidInput(format!("metadata no es JSON válido: {e}")))
        })
        .transpose()?;
    let cwd = std::env::current_dir().map_err(io_err)?;
    let project = resolve_project(project, env_project().as_deref(), &cwd)?;
    let mut service = build_service(&data_dir()?, false)?;
    let outcome = service.store(NewMemory {
        project_id: &project,
        content: text,
        kind: Kind::Project,
        metadata,
        force: false,
    })?;
    match outcome {
        StoreOutcome::Stored(memory) => print_json(&serde_json::to_value(&memory).map_err(io_err)?),
        StoreOutcome::Duplicate(duplicate) => print_json(&json!({
            "stored": false,
            "duplicate_of": {
                "id": duplicate.memory.id,
                "similarity": duplicate.similarity,
            },
        })),
    }
}

fn run_search(query: &str, project: Option<&str>, limit: usize) -> Result<(), MemoryError> {
    let cwd = std::env::current_dir().map_err(io_err)?;
    let project = resolve_project(project, env_project().as_deref(), &cwd)?;
    let service = build_service(&data_dir()?, false)?;
    let hits = service.search(&project, query, limit, &SearchFilter::default())?;
    print_json(&json!({
        "project_id": project,
        "results": serde_json::to_value(&hits).map_err(io_err)?,
    }))
}

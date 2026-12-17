//! Configuración de Claude Code, Codex y Kiro para que arranquen `memory-tool mcp`.

use crate::domain::error::MemoryError;
use serde_json::{json, Map, Value};
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const SERVER_NAME: &str = "memory-tool";

#[derive(Clone, Copy, Debug, clap::ValueEnum)]
pub enum Agent {
    ClaudeCode,
    Codex,
    Kiro,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SetupOutcome {
    Configured(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum AgentStatus {
    Configured,
    NotConfigured,
    PointsElsewhere(String),
    Unreadable(String),
}

fn cfg_err(msg: impl Into<String>) -> MemoryError {
    MemoryError::Config(msg.into())
}

/// Busca un ejecutable respetando `PATHEXT` (shims `.cmd` de npm en Windows).
pub fn find_on_path(name: &str, path_var: &OsStr, cwd: &Path) -> Option<PathBuf> {
    which::which_in(name, Some(path_var), cwd).ok()
}

fn merge_json_config(
    existing: Option<&str>,
    exe: &Path,
    label: &str,
    stdio_type: bool,
) -> Result<String, MemoryError> {
    let mut root = match existing {
        Some(text) if !text.trim().is_empty() => serde_json::from_str::<Value>(text)
            .map_err(|e| cfg_err(format!("el JSON de {label} no se puede leer: {e}")))?,
        _ => Value::Object(Map::new()),
    };
    let obj = root
        .as_object_mut()
        .ok_or_else(|| cfg_err(format!("el JSON de {label} no es un objeto")))?;
    let servers = obj
        .entry("mcpServers")
        .or_insert_with(|| Value::Object(Map::new()))
        .as_object_mut()
        .ok_or_else(|| cfg_err(format!("\"mcpServers\" de {label} no es un objeto")))?;
    let mut entry = Map::new();
    if stdio_type {
        entry.insert("type".into(), json!("stdio"));
    }
    entry.insert("command".into(), json!(exe.to_string_lossy()));
    entry.insert("args".into(), json!(["mcp"]));
    servers.insert(SERVER_NAME.to_string(), Value::Object(entry));
    serde_json::to_string_pretty(&root)
        .map(|s| s + "\n")
        .map_err(|e| cfg_err(e.to_string()))
}

pub fn merge_kiro_config(existing: Option<&str>, exe: &Path) -> Result<String, MemoryError> {
    merge_json_config(existing, exe, "Kiro", false)
}

pub fn merge_claude_config(existing: Option<&str>, exe: &Path) -> Result<String, MemoryError> {
    merge_json_config(existing, exe, "Claude Code", true)
}

pub fn merge_codex_config(existing: Option<&str>, exe: &Path) -> Result<String, MemoryError> {
    use toml_edit::{value, Array, DocumentMut, Item, Table};
    let mut doc: DocumentMut = existing
        .unwrap_or("")
        .parse()
        .map_err(|e| cfg_err(format!("el TOML de Codex no se puede leer: {e}")))?;
    if !doc.contains_key("mcp_servers") {
        let mut t = Table::new();
        t.set_implicit(true);
        doc["mcp_servers"] = Item::Table(t);
    }
    let servers = doc["mcp_servers"]
        .as_table_mut()
        .ok_or_else(|| cfg_err("\"mcp_servers\" de Codex no es una tabla"))?;
    let mut entry = Table::new();
    entry["command"] = value(exe.to_string_lossy().to_string());
    let mut args = Array::new();
    args.push("mcp");
    entry["args"] = value(args);
    servers.insert(SERVER_NAME, Item::Table(entry));
    Ok(doc.to_string())
}

pub(crate) fn read_optional(path: &Path) -> Result<Option<String>, MemoryError> {
    match fs::read_to_string(path) {
        Ok(s) => Ok(Some(s)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(cfg_err(format!("no se pudo leer {}: {e}", path.display()))),
    }
}

fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// Escribe `text` en `<path>.memory-tool.tmp` y lo renombra sobre `path`, así
/// quien lea `path` ve el archivo viejo o el nuevo, nunca uno a medias. En
/// Windows `fs::rename` reemplaza el destino. Si algo falla, borra el temporal.
fn replace_atomically(path: &Path, text: &str) -> std::io::Result<()> {
    let temp = sibling(path, ".memory-tool.tmp");
    let result = write_temp(&temp, text)
        .and_then(|()| copy_permissions(path, &temp))
        .and_then(|()| fs::rename(&temp, path));
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

fn write_temp(temp: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    let mut file = fs::File::create(temp)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()
}

/// En Unix el temporal hereda los permisos del original (p. ej. 0600 en
/// `~/.claude.json`); si el original no existe no hay nada que copiar.
#[cfg(unix)]
fn copy_permissions(original: &Path, temp: &Path) -> std::io::Result<()> {
    match fs::metadata(original) {
        Ok(meta) => fs::set_permissions(temp, meta.permissions()),
        Err(_) => Ok(()),
    }
}

/// En Windows solo existe el atributo de solo lectura; no se copia para poder
/// borrar el temporal si el reemplazo falla.
#[cfg(not(unix))]
fn copy_permissions(_original: &Path, _temp: &Path) -> std::io::Result<()> {
    Ok(())
}

/// Escribe `new_text` en `path` de forma atómica. No escribe si no cambia
/// nada; guarda `<archivo>.bak` solo si todavía no existe, para conservar el
/// original.
pub(crate) fn write_with_backup(
    path: &Path,
    existing: Option<&str>,
    new_text: &str,
) -> Result<(), MemoryError> {
    if existing == Some(new_text) {
        return Ok(());
    }
    let io = |e: std::io::Error| cfg_err(format!("{}: {e}", path.display()));
    if let Some(old) = existing {
        let bak = sibling(path, ".bak");
        if !bak.exists() {
            fs::write(bak, old).map_err(io)?;
        }
    }
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(io)?;
    }
    replace_atomically(path, new_text).map_err(io)
}

fn kiro_path(home: &Path) -> PathBuf {
    home.join(".kiro").join("settings").join("mcp.json")
}

fn codex_path(home: &Path) -> PathBuf {
    home.join(".codex").join("config.toml")
}

fn claude_path(home: &Path) -> PathBuf {
    home.join(".claude.json")
}

/// Ejecuta una herramienta externa (`Command` resuelve los shims `.cmd` con el
/// escapado correcto); cada argumento va por separado. Si falla devuelve el
/// stderr recortado.
fn run_tool(tool: &Path, args: &[&OsStr]) -> Result<(), String> {
    let out = Command::new(tool)
        .args(args)
        .output()
        .map_err(|e| format!("no se pudo ejecutar {}: {e}", tool.display()))?;
    if out.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&out.stderr);
    let stdout = String::from_utf8_lossy(&out.stdout);
    let detail = if stderr.trim().is_empty() {
        stdout
    } else {
        stderr
    };
    Err(detail.trim().to_string())
}

fn locate(name: &str, path_var: &OsStr) -> Option<PathBuf> {
    let cwd = std::env::current_dir().ok()?;
    find_on_path(name, path_var, &cwd)
}

/// Registra el servidor con la CLI del agente. Primero `add`; solo si ya
/// existía se hace `remove` y `add` de nuevo, para no dejar al usuario sin entrada.
fn configure_with_cli(
    tool: &Path,
    remove: &[&str],
    add_prefix: &[&str],
    exe: &Path,
) -> Result<(), MemoryError> {
    let mut add: Vec<&OsStr> = add_prefix.iter().map(OsStr::new).collect();
    add.push(exe.as_os_str());
    add.push(OsStr::new("mcp"));
    let fail = |detail: String| {
        cfg_err(format!(
            "{} no pudo registrar el servidor: {detail}",
            tool.display()
        ))
    };
    match run_tool(tool, &add) {
        Ok(()) => Ok(()),
        Err(first) if first.to_lowercase().contains("already exists") => {
            let remove: Vec<&OsStr> = remove.iter().map(OsStr::new).collect();
            run_tool(tool, &remove).map_err(fail)?;
            run_tool(tool, &add).map_err(fail)
        }
        Err(first) => Err(fail(first)),
    }
}

fn merge_file(
    path: &Path,
    exe: &Path,
    merge: fn(Option<&str>, &Path) -> Result<String, MemoryError>,
) -> Result<SetupOutcome, MemoryError> {
    let existing = read_optional(path)?;
    let merged = merge(existing.as_deref(), exe)?;
    write_with_backup(path, existing.as_deref(), &merged)?;
    Ok(SetupOutcome::Configured(format!(
        "actualizado {}",
        path.display()
    )))
}

pub fn configure(agent: Agent, exe: &Path, home: &Path) -> Result<SetupOutcome, MemoryError> {
    let path_var = std::env::var_os("PATH").unwrap_or_default();
    configure_with(agent, exe, home, &path_var)
}

/// Como `configure`, pero con el `PATH` en el que buscar `claude` y `codex`.
pub fn configure_with(
    agent: Agent,
    exe: &Path,
    home: &Path,
    path_var: &OsStr,
) -> Result<SetupOutcome, MemoryError> {
    match agent {
        Agent::Kiro => merge_file(&kiro_path(home), exe, merge_kiro_config),
        Agent::Codex => match locate("codex", path_var) {
            Some(tool) => {
                configure_with_cli(
                    &tool,
                    &["mcp", "remove", SERVER_NAME],
                    &["mcp", "add", SERVER_NAME, "--"],
                    exe,
                )?;
                Ok(SetupOutcome::Configured(
                    "registrado con \"codex mcp add\"".into(),
                ))
            }
            None => merge_file(&codex_path(home), exe, merge_codex_config),
        },
        Agent::ClaudeCode => match locate("claude", path_var) {
            Some(tool) => {
                configure_with_cli(
                    &tool,
                    &["mcp", "remove", SERVER_NAME, "--scope", "user"],
                    &["mcp", "add", "--scope", "user", SERVER_NAME, "--"],
                    exe,
                )?;
                Ok(SetupOutcome::Configured(
                    "registrado con \"claude mcp add\"".into(),
                ))
            }
            None => merge_file(&claude_path(home), exe, merge_claude_config),
        },
    }
}

fn status_from_command(command: Option<&str>, exe: &Path) -> AgentStatus {
    match command {
        None => AgentStatus::NotConfigured,
        Some(c) if Path::new(c) == exe => AgentStatus::Configured,
        Some(c) => AgentStatus::PointsElsewhere(c.to_string()),
    }
}

fn check_json(path: &Path, exe: &Path) -> AgentStatus {
    let text = match read_optional(path) {
        Ok(Some(t)) => t,
        Ok(None) => return AgentStatus::NotConfigured,
        Err(e) => return AgentStatus::Unreadable(e.to_string()),
    };
    match serde_json::from_str::<Value>(&text) {
        Ok(v) => status_from_command(v["mcpServers"][SERVER_NAME]["command"].as_str(), exe),
        Err(e) => AgentStatus::Unreadable(format!("{}: {e}", path.display())),
    }
}

fn check_toml(path: &Path, exe: &Path) -> AgentStatus {
    let text = match read_optional(path) {
        Ok(Some(t)) => t,
        Ok(None) => return AgentStatus::NotConfigured,
        Err(e) => return AgentStatus::Unreadable(e.to_string()),
    };
    match text.parse::<toml_edit::DocumentMut>() {
        Ok(doc) => status_from_command(
            doc.get("mcp_servers")
                .and_then(|s| s.get(SERVER_NAME))
                .and_then(|s| s.get("command"))
                .and_then(|c| c.as_str()),
            exe,
        ),
        Err(e) => AgentStatus::Unreadable(format!("{}: {e}", path.display())),
    }
}

pub fn check(agent: Agent, exe: &Path, home: &Path) -> AgentStatus {
    match agent {
        Agent::Kiro => check_json(&kiro_path(home), exe),
        Agent::ClaudeCode => check_json(&claude_path(home), exe),
        Agent::Codex => check_toml(&codex_path(home), exe),
    }
}

/// Aviso que `setup` imprime tras configurar `agent`.
pub fn restart_note(agent: Agent) -> String {
    let restart = "Reinicia el agente para que cargue el servidor memory-tool.";
    match agent {
        Agent::ClaudeCode => format!(
            "{restart}\nClaude Code reescribe ~/.claude.json mientras está abierto: si la entrada \
             desaparece, cierra Claude Code, vuelve a ejecutar \"memory-tool setup claude-code\" \
             y confírmalo con \"memory-tool doctor\"."
        ),
        Agent::Codex | Agent::Kiro => restart.to_string(),
    }
}

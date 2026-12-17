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
    ManualCommand(String),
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

pub fn merge_kiro_config(existing: Option<&str>, exe: &Path) -> Result<String, MemoryError> {
    let mut root = match existing {
        Some(text) if !text.trim().is_empty() => serde_json::from_str::<Value>(text)
            .map_err(|e| cfg_err(format!("el JSON de Kiro no se puede leer: {e}")))?,
        _ => Value::Object(Map::new()),
    };
    let obj = root
        .as_object_mut()
        .ok_or_else(|| cfg_err("el JSON de Kiro no es un objeto"))?;
    let servers = obj
        .entry("mcpServers")
        .or_insert_with(|| Value::Object(Map::new()))
        .as_object_mut()
        .ok_or_else(|| cfg_err("\"mcpServers\" de Kiro no es un objeto"))?;
    servers.insert(
        SERVER_NAME.to_string(),
        json!({ "command": exe.to_string_lossy(), "args": ["mcp"] }),
    );
    serde_json::to_string_pretty(&root)
        .map(|s| s + "\n")
        .map_err(|e| cfg_err(e.to_string()))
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

fn read_optional(path: &Path) -> Result<Option<String>, MemoryError> {
    match fs::read_to_string(path) {
        Ok(s) => Ok(Some(s)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(cfg_err(format!("no se pudo leer {}: {e}", path.display()))),
    }
}

/// Escribe `new_text` en `path`, guardando `<archivo>.bak` si ya existía.
fn write_with_backup(
    path: &Path,
    existing: Option<&str>,
    new_text: &str,
) -> Result<(), MemoryError> {
    let io = |e: std::io::Error| cfg_err(format!("{}: {e}", path.display()));
    if let Some(old) = existing {
        let mut bak = path.as_os_str().to_owned();
        bak.push(".bak");
        fs::write(PathBuf::from(bak), old).map_err(io)?;
    }
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(io)?;
    }
    fs::write(path, new_text).map_err(io)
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

fn is_shim(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"))
}

/// Ejecuta una herramienta externa; cada argumento va por separado.
fn run_tool(tool: &Path, args: &[&OsStr]) -> Result<bool, MemoryError> {
    let mut cmd = if is_shim(tool) {
        let mut c = Command::new("cmd");
        c.arg("/C").arg(tool);
        c
    } else {
        Command::new(tool)
    };
    cmd.args(args);
    cmd.output()
        .map(|o| o.status.success())
        .map_err(|e| cfg_err(format!("no se pudo ejecutar {}: {e}", tool.display())))
}

fn locate(name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    let cwd = std::env::current_dir().ok()?;
    find_on_path(name, &path_var, &cwd)
}

/// Quita y vuelve a añadir el servidor con la CLI del agente.
fn configure_with_cli(
    tool: &Path,
    remove: &[&str],
    add_prefix: &[&str],
    exe: &Path,
) -> Result<(), MemoryError> {
    let remove: Vec<&OsStr> = remove.iter().map(OsStr::new).collect();
    let _ = run_tool(tool, &remove); // si no existía, el fallo es esperado
    let mut add: Vec<&OsStr> = add_prefix.iter().map(OsStr::new).collect();
    add.push(exe.as_os_str());
    add.push(OsStr::new("mcp"));
    if run_tool(tool, &add)? {
        Ok(())
    } else {
        Err(cfg_err(format!(
            "{} no pudo registrar el servidor",
            tool.display()
        )))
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
    match agent {
        Agent::Kiro => merge_file(&kiro_path(home), exe, merge_kiro_config),
        Agent::Codex => match locate("codex") {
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
        Agent::ClaudeCode => match locate("claude") {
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
            None => Ok(SetupOutcome::ManualCommand(format!(
                "claude mcp add --scope user {SERVER_NAME} -- \"{}\" mcp",
                exe.display()
            ))),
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

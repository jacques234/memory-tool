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

/// Resultado de un paso de `uninstall`; el texto es el mensaje para el usuario.
#[derive(Debug, Clone, PartialEq)]
pub enum RemovalOutcome {
    Removed(String),
    NotPresent(String),
    /// Existe pero no es de `setup` (o fue editado): no se toca.
    LeftAlone(String),
    /// No se puede quitar desde fuera: pasos para hacerlo a mano.
    ManualSteps(String),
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

fn remove_json_config(existing: &str, label: &str) -> Result<Option<String>, MemoryError> {
    if existing.trim().is_empty() {
        return Ok(None);
    }
    let mut root = serde_json::from_str::<Value>(existing)
        .map_err(|e| cfg_err(format!("el JSON de {label} no se puede leer: {e}")))?;
    let obj = root
        .as_object_mut()
        .ok_or_else(|| cfg_err(format!("el JSON de {label} no es un objeto")))?;
    let Some(servers) = obj.get_mut("mcpServers") else {
        return Ok(None);
    };
    let servers = servers
        .as_object_mut()
        .ok_or_else(|| cfg_err(format!("\"mcpServers\" de {label} no es un objeto")))?;
    // `shift_remove` conserva el orden de las demás entradas.
    if servers.shift_remove(SERVER_NAME).is_none() {
        return Ok(None);
    }
    serde_json::to_string_pretty(&root)
        .map(|s| Some(s + "\n"))
        .map_err(|e| cfg_err(e.to_string()))
}

/// Quita `mcpServers.memory-tool`; `None` si no estaba. Las demás entradas no cambian.
pub fn remove_kiro_config(existing: &str) -> Result<Option<String>, MemoryError> {
    remove_json_config(existing, "Kiro")
}

/// Quita `mcpServers.memory-tool` (ámbito de usuario); `None` si no estaba.
pub fn remove_claude_config(existing: &str) -> Result<Option<String>, MemoryError> {
    remove_json_config(existing, "Claude Code")
}

/// Quita `[mcp_servers.memory-tool]`; `None` si no estaba. Conserva comentarios y tablas.
pub fn remove_codex_config(existing: &str) -> Result<Option<String>, MemoryError> {
    use toml_edit::DocumentMut;
    let mut doc: DocumentMut = existing
        .parse()
        .map_err(|e| cfg_err(format!("el TOML de Codex no se puede leer: {e}")))?;
    let Some(servers) = doc.get_mut("mcp_servers") else {
        return Ok(None);
    };
    let servers = servers
        .as_table_like_mut()
        .ok_or_else(|| cfg_err("\"mcp_servers\" de Codex no es una tabla"))?;
    if servers.remove(SERVER_NAME).is_none() {
        return Ok(None);
    }
    Ok(Some(doc.to_string()))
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

/// Quita el servidor MCP de `agent`, con el `PATH` en el que buscar `claude` y
/// `codex`. El archivo del agente se interpreta siempre antes: si no se puede
/// leer, no se toca ni se llama a la CLI. Con la CLI disponible la entrada la
/// quita ella (igual que `setup` la añadió); si no, se edita el archivo.
pub fn unconfigure_with(
    agent: Agent,
    home: &Path,
    path_var: &OsStr,
) -> Result<RemovalOutcome, MemoryError> {
    type Remove = fn(&str) -> Result<Option<String>, MemoryError>;
    let (path, remove, cli): (PathBuf, Remove, Option<(&str, &[&str])>) = match agent {
        Agent::Kiro => (kiro_path(home), remove_kiro_config, None),
        Agent::Codex => (
            codex_path(home),
            remove_codex_config,
            Some(("codex", &["mcp", "remove", SERVER_NAME])),
        ),
        Agent::ClaudeCode => (
            claude_path(home),
            remove_claude_config,
            Some(("claude", &["mcp", "remove", SERVER_NAME, "--scope", "user"])),
        ),
    };
    let existing = read_optional(&path)?;
    let updated = match existing.as_deref() {
        Some(text) => remove(text)?,
        None => None,
    };
    let not_present =
        || RemovalOutcome::NotPresent(format!("servidor MCP: no estaba en {}", path.display()));
    if let Some((name, args)) = cli {
        if let Some(tool) = locate(name, path_var) {
            let args: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
            return match (run_tool(&tool, &args), updated.is_some()) {
                (Ok(()), _) => Ok(RemovalOutcome::Removed(format!(
                    "servidor MCP quitado con \"{name} mcp remove\""
                ))),
                (Err(detail), true) => Err(cfg_err(format!(
                    "{} no pudo quitar el servidor: {detail}",
                    tool.display()
                ))),
                // El archivo no tiene la entrada y la CLI tampoco la encontró.
                (Err(_), false) => Ok(not_present()),
            };
        }
    }
    match updated {
        Some(text) => {
            write_with_backup(&path, existing.as_deref(), &text)?;
            Ok(RemovalOutcome::Removed(format!(
                "servidor MCP quitado de {}",
                path.display()
            )))
        }
        None => Ok(not_present()),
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

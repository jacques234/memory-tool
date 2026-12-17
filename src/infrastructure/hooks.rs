//! Hook de inicio de sesión e instrucciones gestionadas para cada agente.

use crate::domain::error::MemoryError;
use crate::infrastructure::agents::{find_on_path, read_optional, write_with_backup, Agent};
use serde_json::{json, Map, Value};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

pub const BLOCK_START: &str = "<!-- memory-tool:start -->";
pub const BLOCK_END: &str = "<!-- memory-tool:end -->";

const INSTRUCTIONS: &str = include_str!("instructions.md");
const CLAUDE_MATCHER: &str = "startup|resume|clear|compact";
const CODEX_MATCHER: &str = "startup|resume";
const KIRO_FRONT_MATTER: &str = "---\ninclusion: always\n---\n\n";

#[derive(Debug, Clone, PartialEq)]
pub enum HookOutcome {
    Installed(String),
    Unchanged(String),
    ManualSteps(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum InstructionOutcome {
    Written(String),
    Unchanged(String),
    LeftAlone(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum HookStatus {
    Installed,
    Missing,
    PointsElsewhere(String),
    Unreadable(String),
}

fn cfg_err(msg: impl Into<String>) -> MemoryError {
    MemoryError::Config(msg.into())
}

fn same_path(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

fn which_memory_tool(path_var: &OsStr) -> Option<PathBuf> {
    let cwd = std::env::current_dir().ok()?;
    find_on_path("memory-tool", path_var, &cwd)
}

/// `memory-tool context` si el ejecutable está en el PATH; si no, la ruta
/// absoluta entre comillas y con `/`.
pub fn hook_command(exe: &Path, path_var: &OsStr) -> String {
    match which_memory_tool(path_var) {
        Some(found) if same_path(&found, exe) => "memory-tool context".to_string(),
        _ => format!("\"{}\" context", exe.to_string_lossy().replace('\\', "/")),
    }
}

/// Separa el primer token (con o sin comillas) del resto del comando.
fn split_command(command: &str) -> (String, &str) {
    let c = command.trim();
    if let Some(rest) = c.strip_prefix('"') {
        if let Some(end) = rest.find('"') {
            return (rest[..end].to_string(), rest[end + 1..].trim());
        }
        return (rest.to_string(), "");
    }
    match c.split_once(char::is_whitespace) {
        Some((first, rest)) => (first.to_string(), rest.trim()),
        None => (c.to_string(), ""),
    }
}

pub fn is_memory_tool_hook(command: &str) -> bool {
    let (token, rest) = split_command(command);
    let name = token
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .to_lowercase();
    (name == "memory-tool" || name == "memory-tool.exe") && rest == "context"
}

fn is_bare(command: &str) -> bool {
    let (token, _) = split_command(command);
    !token.contains(['/', '\\'])
}

fn resolves_to_exe(command: &str, exe: &Path, path_var: &OsStr) -> bool {
    let (token, _) = split_command(command);
    if is_bare(command) {
        which_memory_tool(path_var).is_some_and(|found| same_path(&found, exe))
    } else {
        same_path(Path::new(&token), exe)
    }
}

// --- Claude Code -----------------------------------------------------------

pub fn merge_claude_hook(existing: Option<&str>, command: &str) -> Result<String, MemoryError> {
    let label = "settings.json de Claude Code";
    let mut root = match existing {
        Some(text) if !text.trim().is_empty() => serde_json::from_str::<Value>(text)
            .map_err(|e| cfg_err(format!("el JSON de {label} no se puede leer: {e}")))?,
        _ => Value::Object(Map::new()),
    };
    let obj = root
        .as_object_mut()
        .ok_or_else(|| cfg_err(format!("el JSON de {label} no es un objeto")))?;
    let hooks = obj
        .entry("hooks")
        .or_insert_with(|| Value::Object(Map::new()))
        .as_object_mut()
        .ok_or_else(|| cfg_err("\"hooks\" de Claude Code no es un objeto"))?;
    let groups = hooks
        .entry("SessionStart")
        .or_insert_with(|| Value::Array(Vec::new()))
        .as_array_mut()
        .ok_or_else(|| cfg_err("\"hooks.SessionStart\" de Claude Code no es una lista"))?;
    let mut done = false;
    for group in groups.iter_mut() {
        let Some(list) = group.get_mut("hooks").and_then(Value::as_array_mut) else {
            continue;
        };
        for hook in list.iter_mut() {
            let is_ours = hook
                .get("command")
                .and_then(Value::as_str)
                .is_some_and(is_memory_tool_hook);
            if is_ours && !done {
                if let Some(h) = hook.as_object_mut() {
                    h.insert("command".into(), json!(command));
                    done = true;
                }
            }
        }
    }
    if !done {
        groups.push(json!({
            "matcher": CLAUDE_MATCHER,
            "hooks": [{"type": "command", "command": command}],
        }));
    }
    serde_json::to_string_pretty(&root)
        .map(|s| s + "\n")
        .map_err(|e| cfg_err(e.to_string()))
}

fn json_commands(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::String(s) => out.push(s.clone()),
        Value::Array(a) => a.iter().for_each(|v| json_commands(v, out)),
        Value::Object(o) => o.values().for_each(|v| json_commands(v, out)),
        _ => {}
    }
}

// --- Codex -----------------------------------------------------------------

pub fn merge_codex_hook(existing: Option<&str>, command: &str) -> Result<String, MemoryError> {
    use toml_edit::{value, ArrayOfTables, DocumentMut, Item, Table};
    let mut doc: DocumentMut = existing
        .unwrap_or("")
        .parse()
        .map_err(|e| cfg_err(format!("el TOML de Codex no se puede leer: {e}")))?;
    if !doc.contains_key("hooks") {
        let mut t = Table::new();
        t.set_implicit(true);
        doc["hooks"] = Item::Table(t);
    }
    let hooks = doc["hooks"]
        .as_table_mut()
        .ok_or_else(|| cfg_err("\"hooks\" de Codex no es una tabla"))?;
    if !hooks.contains_key("SessionStart") {
        hooks.insert("SessionStart", Item::ArrayOfTables(ArrayOfTables::new()));
    }
    let groups = hooks["SessionStart"]
        .as_array_of_tables_mut()
        .ok_or_else(|| cfg_err("\"hooks.SessionStart\" de Codex no es una lista de tablas"))?;
    let mut done = false;
    for group in groups.iter_mut() {
        let Some(list) = group
            .get_mut("hooks")
            .and_then(Item::as_array_of_tables_mut)
        else {
            continue;
        };
        for hook in list.iter_mut() {
            let is_ours = hook
                .get("command")
                .and_then(Item::as_str)
                .is_some_and(is_memory_tool_hook);
            if is_ours && !done {
                hook["command"] = value(command);
                done = true;
            }
        }
    }
    if !done {
        let mut handler = Table::new();
        handler["type"] = value("command");
        handler["command"] = value(command);
        let mut handlers = ArrayOfTables::new();
        handlers.push(handler);
        let mut group = Table::new();
        group["matcher"] = value(CODEX_MATCHER);
        group.insert("hooks", Item::ArrayOfTables(handlers));
        groups.push(group);
    }
    Ok(doc.to_string())
}

fn codex_commands(text: &str) -> Result<Vec<String>, String> {
    let doc: toml_edit::DocumentMut = text.parse().map_err(|e| format!("{e}"))?;
    let mut out = Vec::new();
    if let Some(groups) = doc
        .get("hooks")
        .and_then(|h| h.get("SessionStart"))
        .and_then(toml_edit::Item::as_array_of_tables)
    {
        for group in groups.iter() {
            if let Some(list) = group
                .get("hooks")
                .and_then(toml_edit::Item::as_array_of_tables)
            {
                out.extend(
                    list.iter()
                        .filter_map(|h| h.get("command").and_then(|c| c.as_str()))
                        .map(str::to_string),
                );
            }
        }
    }
    Ok(out)
}

// --- Bloque gestionado -----------------------------------------------------

pub fn upsert_managed_block(existing: Option<&str>, body: &str) -> Result<String, MemoryError> {
    let block = format!("{BLOCK_START}\n{body}\n{BLOCK_END}\n");
    let Some(text) = existing.filter(|t| !t.is_empty()) else {
        return Ok(block);
    };
    let starts = text.matches(BLOCK_START).count();
    let ends = text.matches(BLOCK_END).count();
    if starts != ends || starts > 1 {
        return Err(cfg_err(
            "los marcadores de memory-tool están incompletos o repetidos; arréglalo a mano \
             (deja un solo par de marcadores o bórralos) y vuelve a ejecutar setup",
        ));
    }
    if let (Some(start), Some(end)) = (text.find(BLOCK_START), text.find(BLOCK_END)) {
        if end < start {
            return Err(cfg_err(
                "los marcadores de memory-tool están en orden inverso; arréglalo a mano \
                 y vuelve a ejecutar setup",
            ));
        }
        let end = end + BLOCK_END.len();
        let after = text[end..].strip_prefix('\n').unwrap_or(&text[end..]);
        return Ok(format!("{}{block}{after}", &text[..start]));
    }
    let mut out = text.to_string();
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out.push('\n');
    out.push_str(&block);
    Ok(out)
}

// --- Rutas -----------------------------------------------------------------

fn hook_file(agent: Agent, home: &Path) -> Option<PathBuf> {
    match agent {
        Agent::ClaudeCode => Some(home.join(".claude").join("settings.json")),
        Agent::Codex => Some(home.join(".codex").join("config.toml")),
        Agent::Kiro => None,
    }
}

fn instructions_file(agent: Agent, home: &Path) -> PathBuf {
    match agent {
        Agent::ClaudeCode => home.join(".claude").join("CLAUDE.md"),
        Agent::Codex => home.join(".codex").join("AGENTS.md"),
        Agent::Kiro => home.join(".kiro").join("steering").join("memory-tool.md"),
    }
}

fn crew_files(home: &Path) -> [PathBuf; 2] {
    let crew = home.join(".kiro").join("crew");
    [crew.join("hooks.json"), crew.join("config.json")]
}

// --- Instalación -----------------------------------------------------------

pub fn kiro_manual_steps(command: &str) -> String {
    format!(
        "Kiro Crew no permite instalar el hook desde fuera. Créalo en el panel de Crew:\n  \
         Agent Capabilities → Hooks → nuevo hook\n  Disparador: AgentSpawn\n  Comando: {command}\n\
         Después comprueba con \"memory-tool doctor\"."
    )
}

pub fn install_session_hook(
    agent: Agent,
    exe: &Path,
    home: &Path,
    path_var: &OsStr,
) -> Result<HookOutcome, MemoryError> {
    let command = hook_command(exe, path_var);
    let Some(path) = hook_file(agent, home) else {
        return Ok(HookOutcome::ManualSteps(kiro_manual_steps(&command)));
    };
    let existing = read_optional(&path)?;
    let merged = match agent {
        Agent::Codex => merge_codex_hook(existing.as_deref(), &command)?,
        _ => merge_claude_hook(existing.as_deref(), &command)?,
    };
    if existing.as_deref() == Some(merged.as_str()) {
        return Ok(HookOutcome::Unchanged(format!(
            "hook de inicio ya instalado en {}",
            path.display()
        )));
    }
    write_with_backup(&path, existing.as_deref(), &merged)?;
    Ok(HookOutcome::Installed(format!(
        "hook de inicio instalado en {}",
        path.display()
    )))
}

pub fn install_instructions(agent: Agent, home: &Path) -> Result<InstructionOutcome, MemoryError> {
    let path = instructions_file(agent, home);
    let existing = read_optional(&path)?;
    if let Agent::Kiro = agent {
        if existing.is_some() {
            return Ok(InstructionOutcome::LeftAlone(format!(
                "{} ya existe; no se toca",
                path.display()
            )));
        }
        let text = format!("{KIRO_FRONT_MATTER}{}", INSTRUCTIONS.trim_end());
        write_with_backup(&path, None, &(text + "\n"))?;
        return Ok(InstructionOutcome::Written(format!(
            "instrucciones creadas en {}",
            path.display()
        )));
    }
    let merged = upsert_managed_block(existing.as_deref(), INSTRUCTIONS.trim_end())?;
    if existing.as_deref() == Some(merged.as_str()) {
        return Ok(InstructionOutcome::Unchanged(format!(
            "instrucciones ya presentes en {}",
            path.display()
        )));
    }
    write_with_backup(&path, existing.as_deref(), &merged)?;
    Ok(InstructionOutcome::Written(format!(
        "instrucciones escritas en {}",
        path.display()
    )))
}

// --- Comprobaciones --------------------------------------------------------

fn classify(commands: Vec<String>, exe: &Path, path_var: &OsStr) -> HookStatus {
    let ours: Vec<String> = commands
        .into_iter()
        .filter(|c| is_memory_tool_hook(c))
        .collect();
    if ours.is_empty() {
        return HookStatus::Missing;
    }
    if ours.iter().any(|c| resolves_to_exe(c, exe, path_var)) {
        return HookStatus::Installed;
    }
    HookStatus::PointsElsewhere(ours[0].clone())
}

pub fn check_session_hook(agent: Agent, exe: &Path, home: &Path, path_var: &OsStr) -> HookStatus {
    if let Agent::Kiro = agent {
        let mut commands = Vec::new();
        for path in crew_files(home) {
            let Ok(Some(text)) = read_optional(&path) else {
                continue;
            };
            if let Ok(v) = serde_json::from_str::<Value>(&text) {
                json_commands(&v, &mut commands);
            }
        }
        return if commands.iter().any(|c| is_memory_tool_hook(c)) {
            HookStatus::Installed
        } else {
            HookStatus::Missing
        };
    }
    let Some(path) = hook_file(agent, home) else {
        return HookStatus::Missing;
    };
    let text = match read_optional(&path) {
        Ok(Some(t)) => t,
        Ok(None) => return HookStatus::Missing,
        Err(e) => return HookStatus::Unreadable(e.to_string()),
    };
    let commands = match agent {
        Agent::Codex => match codex_commands(&text) {
            Ok(c) => c,
            Err(e) => return HookStatus::Unreadable(format!("{}: {e}", path.display())),
        },
        _ => match serde_json::from_str::<Value>(&text) {
            Ok(v) => {
                let mut out = Vec::new();
                if let Some(groups) = v["hooks"]["SessionStart"].as_array() {
                    groups
                        .iter()
                        .for_each(|g| json_commands(&g["hooks"], &mut out));
                }
                out
            }
            Err(e) => return HookStatus::Unreadable(format!("{}: {e}", path.display())),
        },
    };
    classify(commands, exe, path_var)
}

pub fn instructions_present(agent: Agent, home: &Path) -> bool {
    let path = instructions_file(agent, home);
    match agent {
        Agent::Kiro => path.exists(),
        _ => {
            matches!(read_optional(&path), Ok(Some(t)) if t.contains(BLOCK_START) && t.contains(BLOCK_END))
        }
    }
}

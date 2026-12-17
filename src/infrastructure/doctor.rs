//! Installation checks behind `memory-tool doctor`. Creates the data folder and
//! the database if they are missing; never downloads models (only
//! `doctor --download`, handled in the CLI, does).

use std::path::Path;

use crate::infrastructure::hooks::{
    check_session_hook, hook_command, instructions_present, kiro_manual_steps, HookStatus,
};

use crate::domain::ports::{Embedder, Reranker};
use crate::infrastructure::agents::{check, Agent, AgentStatus};
use crate::infrastructure::models::{
    models_present, FastEmbedder, FastReranker, EMBEDDING_DIMENSION, EMBEDDING_MODEL_ID,
};
use crate::infrastructure::paths::{db_path, models_dir};
use crate::infrastructure::store::Store;
use crate::services::project::{resolve_project, PROJECT_ENV};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Ok,
    /// Worth fixing, but does not make `doctor` fail.
    Warn,
    Fail,
}

pub struct Check {
    pub name: String,
    pub level: Level,
    pub detail: String,
    pub fix: Option<String>,
}

/// Whether `doctor` should exit with success: warnings do not count.
pub fn passed(checks: &[Check]) -> bool {
    checks.iter().all(|c| c.level != Level::Fail)
}

fn pass(name: &str, detail: impl Into<String>) -> Check {
    Check {
        name: name.into(),
        level: Level::Ok,
        detail: detail.into(),
        fix: None,
    }
}

fn fail(name: &str, detail: impl Into<String>, fix: &str) -> Check {
    Check {
        name: name.into(),
        level: Level::Fail,
        detail: detail.into(),
        fix: Some(fix.into()),
    }
}

const SETUP_FIX: &str =
    "ejecuta \"memory-tool doctor --download\" o \"memory-tool setup <agente>\"";

fn check_data_dir(data_dir: &Path) -> Check {
    let name = "carpeta de datos";
    let probe = data_dir.join(".doctor-write-test");
    let result = std::fs::create_dir_all(data_dir)
        .and_then(|()| std::fs::write(&probe, b"ok"))
        .and_then(|()| std::fs::remove_file(&probe));
    match result {
        Ok(()) => pass(name, format!("{} es escribible", data_dir.display())),
        Err(e) => fail(
            name,
            format!("{}: {e}", data_dir.display()),
            "revisa los permisos o define MEMORY_TOOL_HOME",
        ),
    }
}

fn check_database(data_dir: &Path, checks: &mut Vec<Check>) {
    let name = "base de datos";
    match Store::open(&db_path(data_dir), EMBEDDING_MODEL_ID, EMBEDDING_DIMENSION) {
        Ok(store) => {
            let version = store.schema_version().map_or_else(
                |e| format!("versión ilegible ({e})"),
                |v| format!("esquema v{v}"),
            );
            checks.push(pass(
                name,
                format!("{} abre ({version})", db_path(data_dir).display()),
            ));
            match store.stored_model() {
                Ok(Some(model)) if model == EMBEDDING_MODEL_ID => {
                    checks.push(pass("modelo registrado", model));
                }
                Ok(other) => checks.push(fail(
                    "modelo registrado",
                    format!("{other:?}, se esperaba {EMBEDDING_MODEL_ID}"),
                    "borra memory.db o usa la versión anterior",
                )),
                Err(e) => checks.push(fail("modelo registrado", e.to_string(), "revisa memory.db")),
            }
        }
        Err(e) => checks.push(fail(name, e.to_string(), "revisa o borra memory.db")),
    }
}

fn check_fts5() -> Check {
    let name = "FTS5";
    let result = rusqlite::Connection::open_in_memory()
        .and_then(|c| c.execute_batch("CREATE VIRTUAL TABLE t USING fts5(x)"));
    match result {
        Ok(()) => pass(name, "disponible"),
        Err(e) => fail(name, e.to_string(), "reinstala el binario oficial"),
    }
}

/// Loads both models (they load lazily on first use) and runs each once.
pub fn model_checks(embedder: &dyn Embedder, reranker: &dyn Reranker) -> Vec<Check> {
    let name = "modelo de embeddings";
    let expected = embedder.dimension();
    let embedding = match embedder.embed_query("doctor") {
        Ok(v) if v.len() == expected => pass(name, format!("carga (dimensión {})", v.len())),
        Ok(v) => fail(
            name,
            format!("dimensión {}, se esperaba {expected}", v.len()),
            SETUP_FIX,
        ),
        Err(e) => fail(name, e.to_string(), SETUP_FIX),
    };
    let name = "modelo de re-ranking";
    let reranking = match reranker.rerank("doctor", &["doctor".to_string()]) {
        Ok(scores) => match scores.as_slice() {
            [score] if (0.0..=1.0).contains(score) => {
                pass(name, format!("carga (puntuación de prueba {score:.3})"))
            }
            _ => fail(
                name,
                format!("puntuación inesperada: {scores:?}"),
                SETUP_FIX,
            ),
        },
        Err(e) => fail(name, e.to_string(), SETUP_FIX),
    };
    vec![embedding, reranking]
}

fn check_models(data_dir: &Path, checks: &mut Vec<Check>) {
    let models = models_dir(data_dir);
    let location = std::env::var("HF_HOME")
        .map(|hf| format!("{hf} (HF_HOME)"))
        .unwrap_or_else(|_| models.display().to_string());
    if !models_present(&models) {
        checks.push(fail(
            "modelos",
            format!("ausentes en {location}"),
            SETUP_FIX,
        ));
        return;
    }
    checks.push(pass("modelos", format!("presentes en {location}")));
    let embedder = FastEmbedder::new(models.clone(), false);
    let reranker = FastReranker::new(models, false);
    checks.extend(model_checks(&embedder, &reranker));
}

fn check_agents(exe: &Path, home: &Path, checks: &mut Vec<Check>) {
    let mut none_configured = true;
    for (label, agent) in [
        ("claude-code", Agent::ClaudeCode),
        ("codex", Agent::Codex),
        ("kiro", Agent::Kiro),
    ] {
        let name = format!("agente {label}");
        let setup = format!("memory-tool setup {label}");
        let status = check(agent, exe, home);
        if status != AgentStatus::NotConfigured {
            none_configured = false;
        }
        let wired = matches!(
            status,
            AgentStatus::Configured | AgentStatus::PointsElsewhere(_)
        );
        checks.push(match status {
            AgentStatus::Configured => pass(&name, "configurado"),
            AgentStatus::NotConfigured => pass(&name, "no configurado (opcional)"),
            AgentStatus::PointsElsewhere(other) => Check {
                name,
                level: Level::Fail,
                detail: format!("apunta a otro ejecutable: {other}"),
                fix: Some(setup),
            },
            AgentStatus::Unreadable(why) => Check {
                name,
                level: Level::Fail,
                detail: why,
                fix: Some("corrige el archivo de configuración del agente".into()),
            },
        });
        if wired {
            check_lifecycle(label, agent, exe, home, checks);
        }
    }
    if none_configured {
        checks.push(Check {
            name: "agentes".into(),
            level: Level::Warn,
            detail: "ningún agente configurado: ejecuta \"memory-tool setup <agente>\"".into(),
            fix: None,
        });
    }
}

fn check_project(cwd: &Path) -> Check {
    let env = std::env::var(PROJECT_ENV).ok();
    match resolve_project(None, env.as_deref(), cwd) {
        Ok(project) => pass("project_id", format!("{project} (en {})", cwd.display())),
        Err(e) => pass("project_id", format!("no deducible aquí: {e}")),
    }
}

pub fn run_checks(data_dir: &Path, exe: &Path, home: &Path, cwd: &Path) -> Vec<Check> {
    let mut checks = vec![check_data_dir(data_dir)];
    check_database(data_dir, &mut checks);
    checks.push(check_fts5());
    check_models(data_dir, &mut checks);
    check_agents(exe, home, &mut checks);
    checks.push(check_project(cwd));
    checks
}

fn warn(name: String, detail: impl Into<String>, fix: impl Into<String>) -> Check {
    Check {
        name,
        level: Level::Warn,
        detail: detail.into(),
        fix: Some(fix.into()),
    }
}

/// Hook and instruction lines for an agent whose MCP server is configured.
/// Only ever warnings: a missing hook does not break the tool.
fn check_lifecycle(label: &str, agent: Agent, exe: &Path, home: &Path, checks: &mut Vec<Check>) {
    let setup = format!("memory-tool setup {label}");
    let path_var = std::env::var_os("PATH").unwrap_or_default();
    let hook = format!("hook {label}");
    checks.push(match check_session_hook(agent, exe, home, &path_var) {
        HookStatus::Installed => pass(&hook, "contexto al inicio de sesión instalado"),
        HookStatus::Missing if matches!(agent, Agent::Kiro) => warn(
            hook,
            "no se encuentra el hook en ~/.kiro/crew",
            kiro_manual_steps(&hook_command(exe, &path_var)),
        ),
        HookStatus::Missing => warn(hook, "hook de inicio no instalado", setup.clone()),
        HookStatus::PointsElsewhere(command) => warn(
            hook,
            format!("el hook ejecuta otro comando: {command}"),
            setup.clone(),
        ),
        HookStatus::Unreadable(why) => warn(hook, why, setup.clone()),
    });
    let name = format!("instrucciones {label}");
    let override_file = home.join(".codex").join("AGENTS.override.md");
    checks.push(if matches!(agent, Agent::Codex) && override_file.exists() {
        warn(
            name,
            "Codex lee AGENTS.override.md en lugar de AGENTS.md: las instrucciones no se aplican",
            "renombra o elimina ~/.codex/AGENTS.override.md, o copia allí el bloque de memory-tool",
        )
    } else if instructions_present(agent, home) {
        pass(&name, "instrucciones presentes")
    } else {
        warn(name, "instrucciones no instaladas", setup)
    });
}

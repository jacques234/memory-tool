//! Installation checks behind `memory-tool doctor`. Read-only: never downloads.

use std::path::Path;

use crate::domain::ports::Embedder;
use crate::infrastructure::agents::{check, Agent, AgentStatus};
use crate::infrastructure::models::{
    models_present, FastEmbedder, EMBEDDING_DIMENSION, EMBEDDING_MODEL_ID,
};
use crate::infrastructure::paths::{db_path, models_dir};
use crate::infrastructure::store::Store;
use crate::services::project::{resolve_project, PROJECT_ENV};

pub struct Check {
    pub name: String,
    pub ok: bool,
    pub detail: String,
    pub fix: Option<String>,
}

fn pass(name: &str, detail: impl Into<String>) -> Check {
    Check {
        name: name.into(),
        ok: true,
        detail: detail.into(),
        fix: None,
    }
}

fn fail(name: &str, detail: impl Into<String>, fix: &str) -> Check {
    Check {
        name: name.into(),
        ok: false,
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
    let embedder = FastEmbedder::new(models, false);
    checks.push(match embedder.embed_query("doctor") {
        Ok(v) if v.len() == EMBEDDING_DIMENSION => pass(
            "modelo de embeddings",
            format!("carga (dimensión {})", v.len()),
        ),
        Ok(v) => fail(
            "modelo de embeddings",
            format!("dimensión {}, se esperaba {EMBEDDING_DIMENSION}", v.len()),
            SETUP_FIX,
        ),
        Err(e) => fail("modelo de embeddings", e.to_string(), SETUP_FIX),
    });
}

fn check_agents(exe: &Path, home: &Path, checks: &mut Vec<Check>) {
    for (label, agent) in [
        ("claude-code", Agent::ClaudeCode),
        ("codex", Agent::Codex),
        ("kiro", Agent::Kiro),
    ] {
        let name = format!("agente {label}");
        let setup = format!("memory-tool setup {label}");
        checks.push(match check(agent, exe, home) {
            AgentStatus::Configured => pass(&name, "configurado"),
            AgentStatus::NotConfigured => pass(&name, "no configurado (opcional)"),
            AgentStatus::PointsElsewhere(other) => Check {
                name,
                ok: false,
                detail: format!("apunta a otro ejecutable: {other}"),
                fix: Some(setup),
            },
            AgentStatus::Unreadable(why) => Check {
                name,
                ok: false,
                detail: why,
                fix: Some("corrige el archivo de configuración del agente".into()),
            },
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

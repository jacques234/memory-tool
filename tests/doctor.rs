mod common;

use common::{FailingReranker, HashEmbedder, ScriptedReranker, TestError};
use memory_tool::infrastructure::agents::{configure, Agent};
use memory_tool::infrastructure::doctor::{model_checks, passed, run_checks, Check, Level};
use std::path::Path;

fn find<'a>(checks: &'a [Check], name: &str) -> Result<&'a Check, TestError> {
    Ok(checks
        .iter()
        .find(|c| c.name == name)
        .ok_or_else(|| format!("falta el check {name}"))?)
}

#[test]
fn model_checks_load_and_score_the_reranker() -> Result<(), TestError> {
    let (reranker, seen) = ScriptedReranker::new(&[]);
    let checks = model_checks(&HashEmbedder, &reranker);
    assert_eq!(find(&checks, "modelo de embeddings")?.level, Level::Ok);
    let rerank = find(&checks, "modelo de re-ranking")?;
    assert_eq!(rerank.level, Level::Ok, "{}", rerank.detail);
    assert_eq!(seen.borrow().len(), 1, "debe puntuar un par");
    Ok(())
}

#[test]
fn model_checks_fail_when_the_reranker_does_not_load() -> Result<(), TestError> {
    let checks = model_checks(&HashEmbedder, &FailingReranker);
    assert_eq!(find(&checks, "modelo de embeddings")?.level, Level::Ok);
    let rerank = find(&checks, "modelo de re-ranking")?;
    assert_eq!(rerank.level, Level::Fail);
    assert!(
        rerank.detail.contains("fallo simulado"),
        "{}",
        rerank.detail
    );
    assert!(rerank.fix.is_some());
    assert!(!passed(&checks));
    Ok(())
}

#[test]
fn doctor_warns_when_no_agent_is_configured() -> Result<(), TestError> {
    let data = tempfile::tempdir()?;
    let home = tempfile::tempdir()?;
    let checks = run_checks(data.path(), Path::new("/bin/mt"), home.path(), home.path());
    for label in ["claude-code", "codex", "kiro"] {
        let agent = find(&checks, &format!("agente {label}"))?;
        assert_eq!(agent.level, Level::Ok);
        assert_eq!(agent.detail, "no configurado (opcional)");
    }
    let warning = find(&checks, "agentes")?;
    assert_eq!(warning.level, Level::Warn);
    assert!(
        warning.detail.contains("memory-tool setup <agente>"),
        "{}",
        warning.detail
    );
    Ok(())
}

#[test]
fn doctor_does_not_warn_when_an_agent_is_configured() -> Result<(), TestError> {
    let data = tempfile::tempdir()?;
    let home = tempfile::tempdir()?;
    let exe = Path::new("/bin/mt");
    configure(Agent::Kiro, exe, home.path())?;
    let checks = run_checks(data.path(), exe, home.path(), home.path());
    assert_eq!(find(&checks, "agente kiro")?.detail, "configurado");
    assert!(checks.iter().all(|c| c.name != "agentes"));
    assert!(checks.iter().all(|c| c.level != Level::Warn));
    Ok(())
}

#[test]
fn a_warning_does_not_fail_doctor() {
    let warn = Check {
        name: "agentes".into(),
        level: Level::Warn,
        detail: "ningún agente configurado".into(),
        fix: None,
    };
    assert!(passed(std::slice::from_ref(&warn)));
}

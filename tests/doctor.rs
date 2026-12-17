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
    assert!(checks.iter().all(|c| c.level != Level::Warn
        || c.name.starts_with("hook ")
        || c.name.starts_with("instrucciones ")));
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

fn configured_home(
    agents: &[Agent],
    with_hook: bool,
    with_instructions: bool,
) -> Result<(tempfile::TempDir, std::path::PathBuf), TestError> {
    use memory_tool::infrastructure::hooks::{install_instructions, install_session_hook};
    let home = tempfile::tempdir()?;
    let exe = home.path().join("bin").join("memory-tool.exe");
    for agent in agents {
        configure(*agent, &exe, home.path())?;
        if with_hook {
            install_session_hook(*agent, &exe, home.path(), std::ffi::OsStr::new(""))?;
        }
        if with_instructions {
            install_instructions(*agent, home.path())?;
        }
    }
    Ok((home, exe))
}

#[test]
fn hook_and_instructions_are_ok_when_installed() -> Result<(), TestError> {
    let data = tempfile::tempdir()?;
    let (home, exe) = configured_home(&[Agent::ClaudeCode, Agent::Codex], true, true)?;
    let checks = run_checks(data.path(), &exe, home.path(), home.path());
    for label in ["claude-code", "codex"] {
        assert_eq!(find(&checks, &format!("hook {label}"))?.level, Level::Ok);
        assert_eq!(
            find(&checks, &format!("instrucciones {label}"))?.level,
            Level::Ok
        );
    }
    assert!(checks.iter().all(|c| c.name != "hook kiro"));
    assert!(checks.iter().all(|c| c.name != "instrucciones kiro"));
    Ok(())
}

#[test]
fn missing_hook_and_instructions_warn_without_failing() -> Result<(), TestError> {
    let data = tempfile::tempdir()?;
    let (home, exe) = configured_home(&[Agent::ClaudeCode], false, false)?;
    let checks = run_checks(data.path(), &exe, home.path(), home.path());
    for name in ["hook claude-code", "instrucciones claude-code"] {
        let c = find(&checks, name)?;
        assert_eq!(c.level, Level::Warn, "{name}");
        assert_eq!(c.fix.as_deref(), Some("memory-tool setup claude-code"));
    }
    let without = run_checks(data.path(), &exe, home.path(), home.path());
    let failing: Vec<_> = without
        .iter()
        .filter(|c| c.level == Level::Fail)
        .map(|c| c.name.clone())
        .collect();
    assert!(
        failing
            .iter()
            .all(|n| !n.starts_with("hook") && !n.starts_with("instrucciones")),
        "{failing:?}"
    );
    Ok(())
}

#[test]
fn kiro_without_hook_warns_with_panel_steps() -> Result<(), TestError> {
    let data = tempfile::tempdir()?;
    let (home, exe) = configured_home(&[Agent::Kiro], false, true)?;
    let checks = run_checks(data.path(), &exe, home.path(), home.path());
    let hook = find(&checks, "hook kiro")?;
    assert_eq!(hook.level, Level::Warn);
    let fix = hook.fix.as_deref().ok_or("sin arreglo")?;
    assert!(fix.contains("AgentSpawn"), "{fix}");
    assert_eq!(find(&checks, "instrucciones kiro")?.level, Level::Ok);
    Ok(())
}

#[test]
fn kiro_hook_found_in_crew_hooks_is_ok() -> Result<(), TestError> {
    let data = tempfile::tempdir()?;
    let (home, exe) = configured_home(&[Agent::Kiro], false, false)?;
    let crew = home.path().join(".kiro").join("crew");
    std::fs::create_dir_all(&crew)?;
    std::fs::write(
        crew.join("hooks.json"),
        r#"{"hooks":[{"command":"memory-tool context"}]}"#,
    )?;
    let checks = run_checks(data.path(), &exe, home.path(), home.path());
    assert_eq!(find(&checks, "hook kiro")?.level, Level::Ok);
    Ok(())
}

#[test]
fn unconfigured_agents_have_no_hook_lines() -> Result<(), TestError> {
    let data = tempfile::tempdir()?;
    let home = tempfile::tempdir()?;
    let checks = run_checks(data.path(), Path::new("/bin/mt"), home.path(), home.path());
    assert!(checks
        .iter()
        .all(|c| !c.name.starts_with("hook ") && !c.name.starts_with("instrucciones ")));
    Ok(())
}

#[test]
fn hook_pointing_elsewhere_warns_with_the_command() -> Result<(), TestError> {
    use memory_tool::infrastructure::hooks::install_session_hook;
    let data = tempfile::tempdir()?;
    let (home, exe) = configured_home(&[Agent::ClaudeCode], false, false)?;
    let other = home.path().join("old").join("memory-tool.exe");
    install_session_hook(
        Agent::ClaudeCode,
        &other,
        home.path(),
        std::ffi::OsStr::new(""),
    )?;
    let checks = run_checks(data.path(), &exe, home.path(), home.path());
    let hook = find(&checks, "hook claude-code")?;
    assert_eq!(hook.level, Level::Warn);
    assert!(
        hook.detail.contains("old/memory-tool.exe"),
        "{}",
        hook.detail
    );
    assert_eq!(hook.fix.as_deref(), Some("memory-tool setup claude-code"));
    Ok(())
}

#[test]
fn unreadable_hook_file_warns() -> Result<(), TestError> {
    let data = tempfile::tempdir()?;
    let (home, exe) = configured_home(&[Agent::ClaudeCode], true, true)?;
    std::fs::write(
        home.path().join(".claude").join("settings.json"),
        "{ no json",
    )?;
    let checks = run_checks(data.path(), &exe, home.path(), home.path());
    assert_eq!(find(&checks, "hook claude-code")?.level, Level::Warn);
    Ok(())
}

#[test]
fn codex_override_warns() -> Result<(), TestError> {
    let data = tempfile::tempdir()?;
    let (home, exe) = configured_home(&[Agent::Codex], true, true)?;
    std::fs::write(home.path().join(".codex").join("AGENTS.override.md"), "x")?;
    let checks = run_checks(data.path(), &exe, home.path(), home.path());
    let c = find(&checks, "instrucciones codex")?;
    assert_eq!(c.level, Level::Warn);
    assert!(c.detail.contains("AGENTS.override.md"), "{}", c.detail);
    Ok(())
}

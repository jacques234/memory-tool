use memory_tool::domain::error::MemoryError;
use memory_tool::infrastructure::agents::{
    check, configure_with, Agent, AgentStatus, RemovalOutcome,
};
use memory_tool::infrastructure::hooks::{
    check_session_hook, install_instructions, install_session_hook, instructions_present,
    HookStatus,
};
use memory_tool::infrastructure::uninstall::{delete_data, uninstall_agent};
use std::ffi::OsString;
use std::fs;
use std::path::Path;

type TestResult = Result<(), Box<dyn std::error::Error>>;

const EXE: &str = "/opt/memory-tool/memory-tool";

fn setup(agent: Agent, home: &Path) -> TestResult {
    let exe = Path::new(EXE);
    let no_path = OsString::new();
    configure_with(agent, exe, home, &no_path)?;
    install_session_hook(agent, exe, home, &no_path)?;
    install_instructions(agent, home)?;
    Ok(())
}

fn names(dir: &Path) -> Result<Vec<String>, std::io::Error> {
    let mut names: Vec<String> = fs::read_dir(dir)?
        .map(|e| e.map(|e| e.file_name().to_string_lossy().into_owned()))
        .collect::<Result<_, _>>()?;
    names.sort();
    Ok(names)
}

#[test]
fn uninstall_agent_undoes_setup_for_every_agent() -> TestResult {
    let exe = Path::new(EXE);
    let no_path = OsString::new();
    for agent in [Agent::ClaudeCode, Agent::Codex, Agent::Kiro] {
        let home = tempfile::tempdir()?;
        setup(agent, home.path())?;
        assert_eq!(check(agent, exe, home.path()), AgentStatus::Configured);

        let steps = uninstall_agent(agent, home.path(), &no_path);
        for step in &steps {
            assert!(step.is_ok(), "{agent:?}: {step:?}");
        }
        assert_eq!(check(agent, exe, home.path()), AgentStatus::NotConfigured);
        assert_eq!(
            check_session_hook(agent, exe, home.path(), &no_path),
            HookStatus::Missing
        );
        assert!(!instructions_present(agent, home.path()), "{agent:?}");

        // Repetirlo no cambia nada ni falla.
        for step in uninstall_agent(agent, home.path(), &no_path) {
            assert!(
                matches!(step, Ok(RemovalOutcome::NotPresent(_))),
                "{agent:?}: {step:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn uninstall_agent_leaves_other_agents_alone() -> TestResult {
    let exe = Path::new(EXE);
    let no_path = OsString::new();
    let home = tempfile::tempdir()?;
    setup(Agent::ClaudeCode, home.path())?;
    setup(Agent::Codex, home.path())?;

    for step in uninstall_agent(Agent::Codex, home.path(), &no_path) {
        assert!(step.is_ok(), "{step:?}");
    }

    assert_eq!(
        check(Agent::ClaudeCode, exe, home.path()),
        AgentStatus::Configured
    );
    assert!(instructions_present(Agent::ClaudeCode, home.path()));
    assert_eq!(
        check(Agent::Codex, exe, home.path()),
        AgentStatus::NotConfigured
    );
    Ok(())
}

#[test]
fn a_file_that_cannot_be_parsed_does_not_stop_the_other_steps() -> TestResult {
    let exe = Path::new(EXE);
    let no_path = OsString::new();
    let home = tempfile::tempdir()?;
    setup(Agent::ClaudeCode, home.path())?;
    let settings = home.path().join(".claude").join("settings.json");
    fs::write(&settings, "{ nope")?;

    let [server, hook, instructions] = uninstall_agent(Agent::ClaudeCode, home.path(), &no_path);

    assert!(
        matches!(server, Ok(RemovalOutcome::Removed(_))),
        "{server:?}"
    );
    assert!(matches!(hook, Err(MemoryError::Config(_))), "{hook:?}");
    assert!(
        matches!(instructions, Ok(RemovalOutcome::Removed(_))),
        "{instructions:?}"
    );
    assert_eq!(fs::read_to_string(&settings)?, "{ nope");
    assert_eq!(
        check(Agent::ClaudeCode, exe, home.path()),
        AgentStatus::NotConfigured
    );
    Ok(())
}

#[test]
fn delete_data_removes_only_what_memory_tool_wrote() -> TestResult {
    let root = tempfile::tempdir()?;
    let data = root.path().join("datos");
    fs::create_dir_all(data.join("models").join("models--x").join("blobs"))?;
    fs::write(
        data.join("models")
            .join("models--x")
            .join("blobs")
            .join("b"),
        "m",
    )?;
    for name in [
        "memory.db",
        "memory.db-wal",
        "memory.db-shm",
        "memory.db.v1.bak",
        "memory.db.v1.bak.tmp",
    ] {
        fs::write(data.join(name), "x")?;
    }
    fs::write(data.join("mis-notas.txt"), "mio")?;
    fs::write(data.join("memory.db.old"), "mio")?;

    let removed = delete_data(&data)?;

    assert_eq!(names(&data)?, ["memory.db.old", "mis-notas.txt"]);
    assert_eq!(removed.len(), 6, "{removed:?}");
    Ok(())
}

#[test]
fn delete_data_removes_the_folder_when_nothing_else_is_left() -> TestResult {
    let root = tempfile::tempdir()?;
    let data = root.path().join("datos");
    fs::create_dir_all(data.join("models"))?;
    fs::write(data.join("memory.db"), "x")?;

    delete_data(&data)?;

    assert!(!data.exists());
    assert!(root.path().exists());
    Ok(())
}

#[test]
fn delete_data_without_a_folder_does_nothing() -> TestResult {
    let root = tempfile::tempdir()?;
    let removed = delete_data(&root.path().join("no-existe"))?;
    assert!(removed.is_empty());
    Ok(())
}

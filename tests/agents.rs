use memory_tool::domain::error::MemoryError;
use memory_tool::infrastructure::agents::{
    check, configure, configure_with, find_on_path, merge_claude_config, merge_codex_config,
    merge_kiro_config, remove_claude_config, remove_codex_config, remove_kiro_config, restart_note,
    unconfigure_with, Agent, AgentStatus, RemovalOutcome, SetupOutcome,
};
use std::path::Path;

type TestResult = Result<(), Box<dyn std::error::Error>>;

const SPACED: &str = r"C:\Users\DELL I7\.cargo\bin\memory-tool.exe";

fn kiro_json(text: &str) -> Result<serde_json::Value, serde_json::Error> {
    serde_json::from_str(text)
}

#[test]
fn kiro_merge_into_empty() -> TestResult {
    let out = merge_kiro_config(None, Path::new("/bin/mt"))?;
    let v = kiro_json(&out)?;
    assert_eq!(v["mcpServers"]["memory-tool"]["command"], "/bin/mt");
    assert_eq!(
        v["mcpServers"]["memory-tool"]["args"],
        serde_json::json!(["mcp"])
    );
    Ok(())
}

#[test]
fn kiro_merge_keeps_other_servers() -> TestResult {
    let existing = r#"{"theme":"dark","mcpServers":{"otro":{"command":"x","args":["a"]}}}"#;
    let out = merge_kiro_config(Some(existing), Path::new("/bin/mt"))?;
    let v = kiro_json(&out)?;
    assert_eq!(v["theme"], "dark");
    assert_eq!(v["mcpServers"]["otro"]["command"], "x");
    assert_eq!(v["mcpServers"]["memory-tool"]["command"], "/bin/mt");
    Ok(())
}

#[test]
fn kiro_merge_is_idempotent() -> TestResult {
    let once = merge_kiro_config(Some(r#"{"a":1}"#), Path::new("/bin/mt"))?;
    let twice = merge_kiro_config(Some(&once), Path::new("/bin/mt"))?;
    assert_eq!(once, twice);
    Ok(())
}

#[test]
fn kiro_invalid_json_is_refused() {
    let r = merge_kiro_config(Some("{no json"), Path::new("/bin/mt"));
    assert!(matches!(r, Err(MemoryError::Config(_))));
}

#[test]
fn codex_merge_keeps_comments_and_tables() -> TestResult {
    let existing =
        "# mi comentario\nmodel = \"x\"\n\n[mcp_servers.otro]\ncommand = \"o\"\nargs = []\n";
    let out = merge_codex_config(Some(existing), Path::new("/bin/mt"))?;
    assert!(out.contains("# mi comentario"));
    assert!(out.contains("model = \"x\""));
    assert!(out.contains("[mcp_servers.otro]"));
    let doc: toml_edit::DocumentMut = out.parse()?;
    let entry = &doc["mcp_servers"]["memory-tool"];
    assert_eq!(entry["command"].as_str(), Some("/bin/mt"));
    assert_eq!(entry["args"].as_array().map(|a| a.len()), Some(1));
    assert_eq!(entry["args"][0].as_str(), Some("mcp"));
    let again = merge_codex_config(Some(&out), Path::new("/bin/mt"))?;
    assert_eq!(out, again);
    Ok(())
}

#[test]
fn codex_invalid_toml_is_refused() {
    let r = merge_codex_config(Some("= nope ["), Path::new("/bin/mt"));
    assert!(matches!(r, Err(MemoryError::Config(_))));
}

#[test]
fn merge_preserves_exe_path_with_spaces() -> TestResult {
    let exe = Path::new(SPACED);
    let v = kiro_json(&merge_kiro_config(None, exe)?)?;
    assert_eq!(v["mcpServers"]["memory-tool"]["command"], SPACED);
    let doc: toml_edit::DocumentMut = merge_codex_config(None, exe)?.parse()?;
    assert_eq!(
        doc["mcp_servers"]["memory-tool"]["command"].as_str(),
        Some(SPACED)
    );
    Ok(())
}

#[cfg(windows)]
#[test]
fn finds_cmd_shim_on_path() -> TestResult {
    let dir = tempfile::tempdir()?;
    let shim = dir.path().join("claude.cmd");
    std::fs::write(&shim, "@echo off\r\n")?;
    let found = find_on_path("claude", dir.path().as_os_str(), dir.path());
    assert_eq!(
        found.map(|p| p.file_name().map(|n| n.to_os_string())),
        Some(Some("claude.cmd".into()))
    );
    Ok(())
}

#[test]
fn find_on_path_returns_none_when_absent() -> TestResult {
    let dir = tempfile::tempdir()?;
    assert!(find_on_path("no-such-tool-xyz", dir.path().as_os_str(), dir.path()).is_none());
    Ok(())
}

#[test]
fn configure_kiro_writes_backup() -> TestResult {
    let home = tempfile::tempdir()?;
    let settings = home.path().join(".kiro").join("settings");
    std::fs::create_dir_all(&settings)?;
    let original = r#"{"mcpServers":{"otro":{"command":"x"}}}"#;
    std::fs::write(settings.join("mcp.json"), original)?;
    let exe = Path::new(SPACED);

    let outcome = configure(Agent::Kiro, exe, home.path())?;
    assert!(matches!(outcome, SetupOutcome::Configured(_)));
    assert_eq!(
        std::fs::read_to_string(settings.join("mcp.json.bak"))?,
        original
    );
    assert_eq!(
        check(Agent::Kiro, exe, home.path()),
        AgentStatus::Configured
    );
    let v = kiro_json(&std::fs::read_to_string(settings.join("mcp.json"))?)?;
    assert_eq!(v["mcpServers"]["otro"]["command"], "x");
    Ok(())
}

#[test]
fn configure_kiro_refuses_unparsable_file_and_leaves_it() -> TestResult {
    let home = tempfile::tempdir()?;
    let settings = home.path().join(".kiro").join("settings");
    std::fs::create_dir_all(&settings)?;
    std::fs::write(settings.join("mcp.json"), "{no json")?;
    let r = configure(Agent::Kiro, Path::new("/bin/mt"), home.path());
    assert!(matches!(r, Err(MemoryError::Config(_))));
    assert_eq!(
        std::fs::read_to_string(settings.join("mcp.json"))?,
        "{no json"
    );
    assert!(!settings.join("mcp.json.bak").exists());
    Ok(())
}

#[test]
fn check_detects_other_exe() -> TestResult {
    let home = tempfile::tempdir()?;
    configure(Agent::Kiro, Path::new("/old/mt"), home.path())?;
    assert_eq!(
        check(Agent::Kiro, Path::new("/new/mt"), home.path()),
        AgentStatus::PointsElsewhere("/old/mt".to_string())
    );
    Ok(())
}

#[test]
fn check_not_configured_and_unreadable() -> TestResult {
    let home = tempfile::tempdir()?;
    let exe = Path::new("/bin/mt");
    assert_eq!(
        check(Agent::Kiro, exe, home.path()),
        AgentStatus::NotConfigured
    );
    assert_eq!(
        check(Agent::Codex, exe, home.path()),
        AgentStatus::NotConfigured
    );
    assert_eq!(
        check(Agent::ClaudeCode, exe, home.path()),
        AgentStatus::NotConfigured
    );
    std::fs::write(home.path().join(".claude.json"), "{no json")?;
    assert!(matches!(
        check(Agent::ClaudeCode, exe, home.path()),
        AgentStatus::Unreadable(_)
    ));
    Ok(())
}

#[test]
fn check_claude_code_reads_user_servers() -> TestResult {
    let home = tempfile::tempdir()?;
    std::fs::write(
        home.path().join(".claude.json"),
        r#"{"mcpServers":{"memory-tool":{"command":"/bin/mt","args":["mcp"]}}}"#,
    )?;
    assert_eq!(
        check(Agent::ClaudeCode, Path::new("/bin/mt"), home.path()),
        AgentStatus::Configured
    );
    Ok(())
}

#[test]
fn check_codex_reads_config_toml() -> TestResult {
    let home = tempfile::tempdir()?;
    let dir = home.path().join(".codex");
    std::fs::create_dir_all(&dir)?;
    std::fs::write(
        dir.join("config.toml"),
        merge_codex_config(None, Path::new("/bin/mt"))?,
    )?;
    assert_eq!(
        check(Agent::Codex, Path::new("/bin/mt"), home.path()),
        AgentStatus::Configured
    );
    Ok(())
}

#[test]
fn claude_merge_keeps_everything_and_order() -> TestResult {
    let existing = r#"{"zeta":1,"alpha":{"k":true},"mcpServers":{"b":{"command":"x"},"a":{"command":"y"}},"omega":[1]}"#;
    let out = merge_claude_config(Some(existing), Path::new("/bin/mt"))?;
    let v = kiro_json(&out)?;
    let keys: Vec<&str> = v
        .as_object()
        .map(|o| o.keys().map(String::as_str).collect())
        .unwrap_or_default();
    assert_eq!(keys, ["zeta", "alpha", "mcpServers", "omega"]);
    let servers: Vec<&str> = v["mcpServers"]
        .as_object()
        .map(|o| o.keys().map(String::as_str).collect())
        .unwrap_or_default();
    assert_eq!(servers, ["b", "a", "memory-tool"]);
    assert_eq!(v["alpha"]["k"], true);
    assert_eq!(v["mcpServers"]["memory-tool"]["type"], "stdio");
    assert_eq!(v["mcpServers"]["memory-tool"]["command"], "/bin/mt");
    assert_eq!(
        v["mcpServers"]["memory-tool"]["args"],
        serde_json::json!(["mcp"])
    );
    assert_eq!(out, merge_claude_config(Some(&out), Path::new("/bin/mt"))?);
    Ok(())
}

#[test]
fn claude_merge_refuses_bad_shapes() {
    for bad in ["{no json", "[1]", r#"{"mcpServers":[]}"#] {
        let r = merge_claude_config(Some(bad), Path::new("/bin/mt"));
        assert!(matches!(r, Err(MemoryError::Config(_))), "{bad}");
    }
}

#[test]
fn kiro_merge_preserves_key_order() -> TestResult {
    let existing = r#"{"z":1,"mcpServers":{"o":{"command":"x"}},"a":2}"#;
    let v = kiro_json(&merge_kiro_config(Some(existing), Path::new("/bin/mt"))?)?;
    let keys: Vec<&str> = v
        .as_object()
        .map(|o| o.keys().map(String::as_str).collect())
        .unwrap_or_default();
    assert_eq!(keys, ["z", "mcpServers", "a"]);
    Ok(())
}

#[test]
fn configure_claude_without_cli_writes_claude_json() -> TestResult {
    let home = tempfile::tempdir()?;
    let empty = tempfile::tempdir()?;
    let exe = Path::new(SPACED);
    let out = configure_with(
        Agent::ClaudeCode,
        exe,
        home.path(),
        empty.path().as_os_str(),
    )?;
    assert!(matches!(out, SetupOutcome::Configured(_)));
    assert_eq!(
        check(Agent::ClaudeCode, exe, home.path()),
        AgentStatus::Configured
    );
    Ok(())
}

#[test]
fn configure_claude_refuses_bad_file_untouched() -> TestResult {
    let home = tempfile::tempdir()?;
    let empty = tempfile::tempdir()?;
    std::fs::write(home.path().join(".claude.json"), "{no json")?;
    let r = configure_with(
        Agent::ClaudeCode,
        Path::new("/bin/mt"),
        home.path(),
        empty.path().as_os_str(),
    );
    assert!(matches!(r, Err(MemoryError::Config(_))));
    assert_eq!(
        std::fs::read_to_string(home.path().join(".claude.json"))?,
        "{no json"
    );
    Ok(())
}

#[test]
fn configure_twice_keeps_pristine_backup() -> TestResult {
    let home = tempfile::tempdir()?;
    let settings = home.path().join(".kiro").join("settings");
    std::fs::create_dir_all(&settings)?;
    let original = r#"{"mcpServers":{"otro":{"command":"x"}}}"#;
    std::fs::write(settings.join("mcp.json"), original)?;
    configure(Agent::Kiro, Path::new("/bin/mt"), home.path())?;
    let after_first = std::fs::read_to_string(settings.join("mcp.json"))?;
    configure(Agent::Kiro, Path::new("/bin/mt"), home.path())?;
    assert_eq!(
        std::fs::read_to_string(settings.join("mcp.json.bak"))?,
        original
    );
    assert_eq!(
        std::fs::read_to_string(settings.join("mcp.json"))?,
        after_first
    );
    // Una segunda ejecución con otra ruta tampoco pisa el .bak original.
    configure(Agent::Kiro, Path::new("/bin/other"), home.path())?;
    assert_eq!(
        std::fs::read_to_string(settings.join("mcp.json.bak"))?,
        original
    );
    Ok(())
}

#[cfg(windows)]
mod shims {
    use super::*;

    /// Shim que registra su línea de argumentos; falla con `fail_msg` si se indica.
    fn make_shim(dir: &Path, name: &str, script_tail: &str) -> std::io::Result<()> {
        let body = format!("@echo off\r\n>> \"%~dp0argv.txt\" echo %*\r\n{script_tail}");
        std::fs::write(dir.join(name), body)
    }

    fn argv(dir: &Path) -> Result<Vec<String>, std::io::Error> {
        Ok(std::fs::read_to_string(dir.join("argv.txt"))?
            .lines()
            .map(|l| l.trim_end().to_string())
            .collect())
    }

    #[test]
    fn claude_cli_receives_exact_args_with_spaces() -> TestResult {
        let root = tempfile::tempdir()?;
        let bin = root.path().join("npm dir");
        std::fs::create_dir_all(&bin)?;
        make_shim(&bin, "claude.cmd", "exit /b 0\r\n")?;
        let home = tempfile::tempdir()?;
        let out = configure_with(
            Agent::ClaudeCode,
            Path::new(SPACED),
            home.path(),
            bin.as_os_str(),
        )?;
        assert!(matches!(out, SetupOutcome::Configured(_)));
        assert_eq!(
            argv(&bin)?,
            [format!(
                "mcp add --scope user memory-tool -- \"{SPACED}\" mcp"
            )]
        );
        assert!(!home.path().join(".claude.json").exists());
        Ok(())
    }

    #[test]
    fn codex_cli_receives_exact_args_with_spaces() -> TestResult {
        let root = tempfile::tempdir()?;
        let bin = root.path().join("npm dir");
        std::fs::create_dir_all(&bin)?;
        make_shim(&bin, "codex.cmd", "exit /b 0\r\n")?;
        let home = tempfile::tempdir()?;
        configure_with(
            Agent::Codex,
            Path::new(SPACED),
            home.path(),
            bin.as_os_str(),
        )?;
        assert_eq!(
            argv(&bin)?,
            [format!("mcp add memory-tool -- \"{SPACED}\" mcp")]
        );
        Ok(())
    }

    #[test]
    fn existing_entry_is_removed_then_added() -> TestResult {
        let root = tempfile::tempdir()?;
        let bin = root.path().join("npm dir");
        std::fs::create_dir_all(&bin)?;
        // El primer `add` falla con "already exists"; tras `remove` funciona.
        let tail = "if \"%2\"==\"remove\" (echo.>\"%~dp0removed\" & exit /b 0)\r\n\
                    if \"%2\"==\"add\" if not exist \"%~dp0removed\" (echo already exists 1>&2 & exit /b 1)\r\n";
        make_shim(&bin, "codex.cmd", tail)?;
        let home = tempfile::tempdir()?;
        configure_with(
            Agent::Codex,
            Path::new("/bin/mt"),
            home.path(),
            bin.as_os_str(),
        )?;
        let lines = argv(&bin)?;
        assert_eq!(lines.len(), 3, "{lines:?}");
        assert!(lines[0].starts_with("mcp add"));
        assert!(lines[1].starts_with("mcp remove"));
        assert!(lines[2].starts_with("mcp add"));
        Ok(())
    }

    #[test]
    fn failed_add_reports_stderr_and_does_not_remove() -> TestResult {
        let root = tempfile::tempdir()?;
        let bin = root.path().join("npm dir");
        std::fs::create_dir_all(&bin)?;
        make_shim(&bin, "claude.cmd", "echo boom reason 1>&2\r\nexit /b 1\r\n")?;
        let home = tempfile::tempdir()?;
        let r = configure_with(
            Agent::ClaudeCode,
            Path::new("/bin/mt"),
            home.path(),
            bin.as_os_str(),
        );
        match r {
            Err(MemoryError::Config(m)) => assert!(m.contains("boom reason"), "{m}"),
            other => panic!("inesperado: {other:?}"),
        }
        assert_eq!(argv(&bin)?.len(), 1);
        Ok(())
    }

    #[test]
    fn claude_cli_removes_existing_entry() -> TestResult {
        let root = tempfile::tempdir()?;
        let bin = root.path().join("npm dir");
        std::fs::create_dir_all(&bin)?;
        make_shim(&bin, "claude.cmd", "exit /b 0\r\n")?;
        let home = tempfile::tempdir()?;
        let config = home.path().join(".claude.json");
        let text = merge_claude_config(None, Path::new(SPACED))?;
        std::fs::write(&config, &text)?;
        let out = unconfigure_with(Agent::ClaudeCode, home.path(), bin.as_os_str())?;
        assert!(matches!(out, RemovalOutcome::Removed(_)), "{out:?}");
        assert_eq!(argv(&bin)?, ["mcp remove memory-tool --scope user"]);
        // La CLI es quien edita el archivo: memory-tool no lo toca.
        assert_eq!(std::fs::read_to_string(&config)?, text);
        assert!(!home.path().join(".claude.json.bak").exists());
        Ok(())
    }

    #[test]
    fn codex_cli_removes_existing_entry() -> TestResult {
        let root = tempfile::tempdir()?;
        let bin = root.path().join("npm dir");
        std::fs::create_dir_all(&bin)?;
        make_shim(&bin, "codex.cmd", "exit /b 0\r\n")?;
        let home = tempfile::tempdir()?;
        std::fs::create_dir_all(home.path().join(".codex"))?;
        std::fs::write(
            home.path().join(".codex").join("config.toml"),
            merge_codex_config(None, Path::new(SPACED))?,
        )?;
        let out = unconfigure_with(Agent::Codex, home.path(), bin.as_os_str())?;
        assert!(matches!(out, RemovalOutcome::Removed(_)), "{out:?}");
        assert_eq!(argv(&bin)?, ["mcp remove memory-tool"]);
        Ok(())
    }

    #[test]
    fn failed_cli_remove_reports_stderr_when_entry_exists() -> TestResult {
        let root = tempfile::tempdir()?;
        let bin = root.path().join("npm dir");
        std::fs::create_dir_all(&bin)?;
        make_shim(&bin, "claude.cmd", "echo boom reason 1>&2\r\nexit /b 1\r\n")?;
        let home = tempfile::tempdir()?;
        std::fs::write(
            home.path().join(".claude.json"),
            merge_claude_config(None, Path::new("/bin/mt"))?,
        )?;
        let r = unconfigure_with(Agent::ClaudeCode, home.path(), bin.as_os_str());
        match r {
            Err(MemoryError::Config(m)) => assert!(m.contains("boom reason"), "{m}"),
            other => panic!("inesperado: {other:?}"),
        }
        Ok(())
    }

    #[test]
    fn failed_cli_remove_without_entry_is_not_present() -> TestResult {
        let root = tempfile::tempdir()?;
        let bin = root.path().join("npm dir");
        std::fs::create_dir_all(&bin)?;
        make_shim(
            &bin,
            "claude.cmd",
            "echo no such server 1>&2\r\nexit /b 1\r\n",
        )?;
        let home = tempfile::tempdir()?;
        let out = unconfigure_with(Agent::ClaudeCode, home.path(), bin.as_os_str())?;
        assert!(matches!(out, RemovalOutcome::NotPresent(_)), "{out:?}");
        assert!(!home.path().join(".claude.json").exists());
        Ok(())
    }

    #[test]
    fn unparsable_file_is_refused_before_calling_the_cli() -> TestResult {
        let root = tempfile::tempdir()?;
        let bin = root.path().join("npm dir");
        std::fs::create_dir_all(&bin)?;
        make_shim(&bin, "claude.cmd", "exit /b 0\r\n")?;
        let home = tempfile::tempdir()?;
        std::fs::write(home.path().join(".claude.json"), "{no json")?;
        let r = unconfigure_with(Agent::ClaudeCode, home.path(), bin.as_os_str());
        assert!(matches!(r, Err(MemoryError::Config(_))), "{r:?}");
        assert!(!bin.join("argv.txt").exists(), "la CLI no debía ejecutarse");
        Ok(())
    }
}

/// `setup` replaces the file with a rename: a hard link to the old file keeps
/// the old content, which proves the original was never truncated in place.
#[test]
fn configure_replaces_file_atomically_without_temp_leftovers() -> TestResult {
    let home = tempfile::tempdir()?;
    let empty = tempfile::tempdir()?;
    let config = home.path().join(".claude.json");
    let original = r#"{"projects":{"a":1}}"#;
    std::fs::write(&config, original)?;
    let alias = home.path().join("alias.json");
    std::fs::hard_link(&config, &alias)?;
    let temp = home.path().join(".claude.json.memory-tool.tmp");
    std::fs::write(&temp, "stale")?;

    configure_with(
        Agent::ClaudeCode,
        Path::new("/bin/mt"),
        home.path(),
        empty.path().as_os_str(),
    )?;

    assert_eq!(
        std::fs::read_to_string(&alias)?,
        original,
        "original truncated in place"
    );
    assert!(!temp.exists(), "temp file left behind");
    let v = kiro_json(&std::fs::read_to_string(&config)?)?;
    assert_eq!(v["projects"]["a"], 1);
    assert_eq!(v["mcpServers"]["memory-tool"]["command"], "/bin/mt");
    assert_eq!(
        std::fs::read_to_string(home.path().join(".claude.json.bak"))?,
        original
    );
    Ok(())
}

#[test]
fn configure_new_file_leaves_no_temp() -> TestResult {
    let home = tempfile::tempdir()?;
    configure(Agent::Kiro, Path::new("/bin/mt"), home.path())?;
    let settings = home.path().join(".kiro").join("settings");
    let names: Vec<String> = std::fs::read_dir(&settings)?
        .map(|e| e.map(|e| e.file_name().to_string_lossy().into_owned()))
        .collect::<Result<_, _>>()?;
    assert_eq!(names, ["mcp.json"]);
    Ok(())
}

#[test]
fn restart_note_mentions_restart_and_claude_specifics() {
    for agent in [Agent::ClaudeCode, Agent::Codex, Agent::Kiro] {
        assert!(restart_note(agent).contains("Reinicia"), "{agent:?}");
    }
    let claude = restart_note(Agent::ClaudeCode);
    assert!(claude.contains("cierra Claude Code"), "{claude}");
    assert!(claude.contains("memory-tool doctor"), "{claude}");
    assert!(!restart_note(Agent::Kiro).contains("Claude Code"));
}

#[cfg(windows)]
#[test]
fn failed_rename_cleans_temp_and_keeps_original() -> TestResult {
    use std::os::windows::fs::OpenOptionsExt;
    let home = tempfile::tempdir()?;
    let empty = tempfile::tempdir()?;
    let config = home.path().join(".claude.json");
    std::fs::write(&config, "{}")?;
    // Open without FILE_SHARE_DELETE but with FILE_SHARE_READ: setup can read
    // the file, but replacing it fails.
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0x1)
        .open(&config)?;
    let r = configure_with(
        Agent::ClaudeCode,
        Path::new("/bin/mt"),
        home.path(),
        empty.path().as_os_str(),
    );
    drop(lock);
    assert!(matches!(r, Err(MemoryError::Config(_))), "{r:?}");
    assert!(!home.path().join(".claude.json.memory-tool.tmp").exists());
    assert_eq!(std::fs::read_to_string(&config)?, "{}");
    Ok(())
}

// --- uninstall ---------------------------------------------------------------

#[test]
fn kiro_remove_keeps_other_servers_and_order() -> TestResult {
    let existing = r#"{"z":1,"mcpServers":{"a":{"command":"x"},"memory-tool":{"command":"/bin/mt","args":["mcp"]},"b":{"command":"y"}},"theme":"dark"}"#;
    let out = remove_kiro_config(existing)?.ok_or("esperaba un cambio")?;
    let v = kiro_json(&out)?;
    assert!(v["mcpServers"].get("memory-tool").is_none());
    let top: Vec<&str> = v
        .as_object()
        .map(|o| o.keys().map(String::as_str).collect())
        .unwrap_or_default();
    assert_eq!(top, ["z", "mcpServers", "theme"]);
    let servers: Vec<&str> = v["mcpServers"]
        .as_object()
        .map(|o| o.keys().map(String::as_str).collect())
        .unwrap_or_default();
    assert_eq!(servers, ["a", "b"]);
    assert_eq!(v["mcpServers"]["b"]["command"], "y");
    Ok(())
}

#[test]
fn remove_undoes_merge() -> TestResult {
    let original = r#"{"theme":"dark","mcpServers":{"otro":{"command":"x","args":["a"]}}}"#;
    let merged = merge_kiro_config(Some(original), Path::new(SPACED))?;
    let removed = remove_kiro_config(&merged)?.ok_or("esperaba un cambio")?;
    assert_eq!(kiro_json(&removed)?, kiro_json(original)?);

    let merged = merge_claude_config(Some(original), Path::new(SPACED))?;
    let removed = remove_claude_config(&merged)?.ok_or("esperaba un cambio")?;
    assert_eq!(kiro_json(&removed)?, kiro_json(original)?);
    Ok(())
}

#[test]
fn remove_without_entry_changes_nothing() -> TestResult {
    assert_eq!(remove_kiro_config("")?, None);
    assert_eq!(remove_kiro_config(r#"{"a":1}"#)?, None);
    assert_eq!(
        remove_claude_config(r#"{"mcpServers":{"otro":{"command":"x"}}}"#)?,
        None
    );
    assert_eq!(remove_codex_config("")?, None);
    assert_eq!(
        remove_codex_config("model = \"x\"\n\n[mcp_servers.otro]\ncommand = \"o\"\n")?,
        None
    );
    Ok(())
}

#[test]
fn remove_refuses_what_it_cannot_parse() {
    for bad in ["{no json", "[]", r#"{"mcpServers": []}"#] {
        let r = remove_kiro_config(bad);
        assert!(matches!(r, Err(MemoryError::Config(_))), "{bad}: {r:?}");
        let r = remove_claude_config(bad);
        assert!(matches!(r, Err(MemoryError::Config(_))), "{bad}: {r:?}");
    }
    for bad in ["= nope [", "mcp_servers = 1\n"] {
        let r = remove_codex_config(bad);
        assert!(matches!(r, Err(MemoryError::Config(_))), "{bad}: {r:?}");
    }
}

#[test]
fn codex_remove_keeps_comments_and_other_tables() -> TestResult {
    let original =
        "# mi comentario\nmodel = \"x\"\n\n[mcp_servers.otro]\ncommand = \"o\" # nota\nargs = []\n";
    let merged = merge_codex_config(Some(original), Path::new(SPACED))?;
    assert!(merged.contains("[mcp_servers.memory-tool]"));
    let removed = remove_codex_config(&merged)?.ok_or("esperaba un cambio")?;
    assert_eq!(removed, original);

    // Solo estaba memory-tool: el resto del archivo queda igual.
    let only = merge_codex_config(Some("# c\nmodel = \"x\"\n"), Path::new("/bin/mt"))?;
    let removed = remove_codex_config(&only)?.ok_or("esperaba un cambio")?;
    assert!(removed.starts_with("# c\nmodel = \"x\"\n"));
    assert!(!removed.contains("memory-tool"));
    let doc: toml_edit::DocumentMut = removed.parse()?;
    assert_eq!(doc["model"].as_str(), Some("x"));
    Ok(())
}

#[test]
fn unconfigure_kiro_removes_entry_and_keeps_backup() -> TestResult {
    let home = tempfile::tempdir()?;
    let empty = tempfile::tempdir()?;
    let settings = home.path().join(".kiro").join("settings");
    std::fs::create_dir_all(&settings)?;
    let original = r#"{"mcpServers":{"otro":{"command":"x"}}}"#;
    std::fs::write(settings.join("mcp.json"), original)?;
    let exe = Path::new(SPACED);
    configure(Agent::Kiro, exe, home.path())?;

    let out = unconfigure_with(Agent::Kiro, home.path(), empty.path().as_os_str())?;
    assert!(matches!(out, RemovalOutcome::Removed(_)), "{out:?}");
    assert_eq!(
        check(Agent::Kiro, exe, home.path()),
        AgentStatus::NotConfigured
    );
    let text = std::fs::read_to_string(settings.join("mcp.json"))?;
    assert_eq!(kiro_json(&text)?, kiro_json(original)?);
    assert_eq!(
        std::fs::read_to_string(settings.join("mcp.json.bak"))?,
        original
    );

    // Segunda vez: nada que quitar y el archivo no cambia.
    let again = unconfigure_with(Agent::Kiro, home.path(), empty.path().as_os_str())?;
    assert!(matches!(again, RemovalOutcome::NotPresent(_)), "{again:?}");
    assert_eq!(std::fs::read_to_string(settings.join("mcp.json"))?, text);
    Ok(())
}

#[test]
fn unconfigure_without_files_is_not_present() -> TestResult {
    let home = tempfile::tempdir()?;
    let empty = tempfile::tempdir()?;
    for agent in [Agent::ClaudeCode, Agent::Codex, Agent::Kiro] {
        let out = unconfigure_with(agent, home.path(), empty.path().as_os_str())?;
        assert!(
            matches!(out, RemovalOutcome::NotPresent(_)),
            "{agent:?}: {out:?}"
        );
    }
    assert_eq!(std::fs::read_dir(home.path())?.count(), 0);
    Ok(())
}

#[test]
fn unconfigure_claude_and_codex_without_cli_edit_the_files() -> TestResult {
    let home = tempfile::tempdir()?;
    let empty = tempfile::tempdir()?;
    let exe = Path::new(SPACED);
    for agent in [Agent::ClaudeCode, Agent::Codex] {
        configure_with(agent, exe, home.path(), empty.path().as_os_str())?;
        assert_eq!(check(agent, exe, home.path()), AgentStatus::Configured);
        let out = unconfigure_with(agent, home.path(), empty.path().as_os_str())?;
        assert!(
            matches!(out, RemovalOutcome::Removed(_)),
            "{agent:?}: {out:?}"
        );
        assert_eq!(check(agent, exe, home.path()), AgentStatus::NotConfigured);
    }
    Ok(())
}

#[test]
fn unconfigure_refuses_unparsable_file_and_leaves_it() -> TestResult {
    let home = tempfile::tempdir()?;
    let empty = tempfile::tempdir()?;
    let settings = home.path().join(".kiro").join("settings");
    std::fs::create_dir_all(&settings)?;
    std::fs::write(settings.join("mcp.json"), "{no json")?;
    std::fs::write(home.path().join(".claude.json"), "{no json")?;
    for agent in [Agent::Kiro, Agent::ClaudeCode] {
        let r = unconfigure_with(agent, home.path(), empty.path().as_os_str());
        assert!(matches!(r, Err(MemoryError::Config(_))), "{agent:?}: {r:?}");
    }
    assert_eq!(
        std::fs::read_to_string(settings.join("mcp.json"))?,
        "{no json"
    );
    assert!(!settings.join("mcp.json.bak").exists());
    assert_eq!(
        std::fs::read_to_string(home.path().join(".claude.json"))?,
        "{no json"
    );
    assert!(!home.path().join(".claude.json.bak").exists());
    Ok(())
}

/// Igual que `setup`: el archivo se reemplaza con un rename, nunca se trunca.
#[test]
fn unconfigure_replaces_file_atomically_without_temp_leftovers() -> TestResult {
    let home = tempfile::tempdir()?;
    let empty = tempfile::tempdir()?;
    let config = home.path().join(".claude.json");
    let configured = merge_claude_config(Some(r#"{"projects":{"a":1}}"#), Path::new("/bin/mt"))?;
    std::fs::write(&config, &configured)?;
    let alias = home.path().join("alias.json");
    std::fs::hard_link(&config, &alias)?;
    let temp = home.path().join(".claude.json.memory-tool.tmp");
    std::fs::write(&temp, "stale")?;

    unconfigure_with(Agent::ClaudeCode, home.path(), empty.path().as_os_str())?;

    assert_eq!(
        std::fs::read_to_string(&alias)?,
        configured,
        "original truncated in place"
    );
    assert!(!temp.exists(), "temp file left behind");
    let v = kiro_json(&std::fs::read_to_string(&config)?)?;
    assert_eq!(v["projects"]["a"], 1);
    assert!(v["mcpServers"].get("memory-tool").is_none());
    assert_eq!(
        std::fs::read_to_string(home.path().join(".claude.json.bak"))?,
        configured
    );
    Ok(())
}

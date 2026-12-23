use memory_tool::infrastructure::agents::Agent;
use memory_tool::infrastructure::hooks::{
    check_session_hook, hook_command, install_instructions, install_session_hook,
    instructions_present, is_memory_tool_hook, merge_claude_hook, merge_codex_hook,
    upsert_managed_block, HookOutcome, HookStatus, InstructionOutcome, BLOCK_END, BLOCK_START,
};
use std::ffi::OsString;
use std::fs;
use std::path::Path;

type TestResult = Result<(), Box<dyn std::error::Error>>;

const USER_SETTINGS: &str = r#"{
  "model": "opus",
  "hooks": {
    "PreToolUse": [
      {
        "matcher": "Bash",
        "hooks": [
          {"type": "command", "command": "node \"$HOME/.claude/hooks/conventional-commit.js\""}
        ]
      }
    ],
    "PostToolUse": [
      {
        "matcher": "Edit",
        "hooks": [
          {"type": "command", "command": "node \"$HOME/.claude/hooks/format.js\""}
        ]
      }
    ]
  },
  "theme": "dark"
}
"#;

fn exe_name() -> &'static str {
    if cfg!(windows) {
        "memory-tool.exe"
    } else {
        "memory-tool"
    }
}

/// Crea un ejecutable vacío. En Unix un archivo solo se encuentra en el PATH
/// si tiene permiso de ejecución; en Windows basta la extensión.
fn write_fake_exe(path: &Path) -> std::io::Result<()> {
    fs::write(path, "")?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o755))?;
    }
    Ok(())
}

fn keys(v: &serde_json::Value) -> Vec<String> {
    v.as_object()
        .map(|o| o.keys().cloned().collect())
        .unwrap_or_default()
}

#[test]
fn hook_command_uses_bare_name_on_path() -> TestResult {
    let tmp = tempfile::tempdir()?;
    let bin = tmp.path().join("bin");
    fs::create_dir_all(&bin)?;
    let exe = bin.join(exe_name());
    write_fake_exe(&exe)?;
    let path_var = std::env::join_paths([&bin])?;
    assert_eq!(hook_command(&exe, &path_var), "memory-tool context");
    Ok(())
}

#[test]
fn hook_command_quotes_absolute_path_with_spaces() -> TestResult {
    let tmp = tempfile::tempdir()?;
    let bin = tmp.path().join("DELL I7").join("bin");
    fs::create_dir_all(&bin)?;
    let exe = bin.join(exe_name());
    fs::write(&exe, "")?;
    let expected = format!("\"{}\" context", exe.to_string_lossy().replace('\\', "/"));
    assert_eq!(hook_command(&exe, &OsString::new()), expected);
    Ok(())
}

#[test]
fn is_memory_tool_hook_cases() {
    assert!(is_memory_tool_hook("memory-tool context"));
    assert!(is_memory_tool_hook("\"C:/x y/memory-tool.exe\" context"));
    assert!(is_memory_tool_hook("C:/x/memory-tool.EXE context"));
    assert!(!is_memory_tool_hook("node \"$HOME/.claude/hooks/x.js\""));
    assert!(!is_memory_tool_hook("memory-tool mcp"));
    assert!(!is_memory_tool_hook("memory-tool context extra"));
}

#[test]
fn claude_hook_preserves_existing_hooks() -> TestResult {
    let before: serde_json::Value = serde_json::from_str(USER_SETTINGS)?;
    let out = merge_claude_hook(Some(USER_SETTINGS), "memory-tool context")?;
    let after: serde_json::Value = serde_json::from_str(&out)?;
    assert_eq!(keys(&before), keys(&after));
    assert_eq!(keys(&before["hooks"]), ["PreToolUse", "PostToolUse"]);
    assert_eq!(
        keys(&after["hooks"]),
        ["PreToolUse", "PostToolUse", "SessionStart"]
    );
    assert_eq!(before["hooks"]["PreToolUse"], after["hooks"]["PreToolUse"]);
    assert_eq!(
        before["hooks"]["PostToolUse"],
        after["hooks"]["PostToolUse"]
    );
    assert_eq!(after["theme"], "dark");
    let group = &after["hooks"]["SessionStart"][0];
    assert_eq!(group["matcher"], "startup|resume|clear|compact");
    assert_eq!(group["hooks"][0]["type"], "command");
    assert_eq!(group["hooks"][0]["command"], "memory-tool context");

    // idempotente
    let again = merge_claude_hook(Some(&out), "memory-tool context")?;
    assert_eq!(out, again);

    // apunta a otro exe: se actualiza sin duplicar
    let other = merge_claude_hook(Some(&out), "\"C:/y/memory-tool.exe\" context")?;
    let v: serde_json::Value = serde_json::from_str(&other)?;
    assert_eq!(v["hooks"]["SessionStart"].as_array().map(Vec::len), Some(1));
    assert_eq!(
        v["hooks"]["SessionStart"][0]["hooks"][0]["command"],
        "\"C:/y/memory-tool.exe\" context"
    );
    Ok(())
}

#[test]
fn codex_hook_preserves_comments_and_servers() -> TestResult {
    let toml = "# mi config\nmodel = \"gpt\"\n\n[mcp_servers.memory-tool]\ncommand = \"x\" # nota\nargs = [\"mcp\"]\n";
    let out = merge_codex_hook(Some(toml), "memory-tool context")?;
    assert!(out.starts_with("# mi config\nmodel = \"gpt\""));
    assert!(out.contains("command = \"x\" # nota"));
    assert!(out.contains("[[hooks.SessionStart]]"));
    assert!(out.contains("matcher = \"startup|resume\""));
    assert!(out.contains("[[hooks.SessionStart.hooks]]"));
    assert!(out.contains("type = \"command\""));
    assert!(out.contains("command = \"memory-tool context\""));
    let again = merge_codex_hook(Some(&out), "memory-tool context")?;
    assert_eq!(out, again);
    let other = merge_codex_hook(Some(&out), "\"C:/y/memory-tool.exe\" context")?;
    assert_eq!(other.matches("[[hooks.SessionStart]]").count(), 1);
    assert!(other.contains("C:/y/memory-tool.exe"));
    Ok(())
}

#[test]
fn invalid_files_are_refused_untouched() -> TestResult {
    assert!(merge_claude_hook(Some("{ nope"), "memory-tool context").is_err());
    assert!(merge_codex_hook(Some("= nope ["), "memory-tool context").is_err());

    let home = tempfile::tempdir()?;
    let settings = home.path().join(".claude").join("settings.json");
    fs::create_dir_all(home.path().join(".claude"))?;
    fs::write(&settings, "{ nope")?;
    let exe = home.path().join(exe_name());
    assert!(install_session_hook(Agent::ClaudeCode, &exe, home.path(), &OsString::new()).is_err());
    assert_eq!(fs::read_to_string(&settings)?, "{ nope");
    assert!(!home
        .path()
        .join(".claude")
        .join("settings.json.bak")
        .exists());
    Ok(())
}

#[test]
fn managed_block_insert_replace_and_keep_user_text() -> TestResult {
    let fresh = upsert_managed_block(None, "uno")?;
    assert_eq!(fresh, format!("{BLOCK_START}\nuno\n{BLOCK_END}\n"));

    let with_user = upsert_managed_block(Some("mis notas"), "uno")?;
    assert_eq!(
        with_user,
        format!("mis notas\n\n{BLOCK_START}\nuno\n{BLOCK_END}\n")
    );

    let replaced = upsert_managed_block(Some(&format!("antes\n\n{with_user}despues\n")), "dos")?;
    assert!(replaced.starts_with("antes\n\n"));
    assert!(replaced.contains(&format!("{BLOCK_START}\ndos\n{BLOCK_END}\n")));
    assert!(!replaced.contains("uno"));
    assert!(replaced.ends_with("despues\n"));
    assert_eq!(upsert_managed_block(Some(&replaced), "dos")?, replaced);
    Ok(())
}

#[test]
fn kiro_steering_created_only_if_missing() -> TestResult {
    let home = tempfile::tempdir()?;
    let steering = home
        .path()
        .join(".kiro")
        .join("steering")
        .join("memory-tool.md");
    let first = install_instructions(Agent::Kiro, home.path())?;
    assert!(matches!(first, InstructionOutcome::Written(_)));
    let text = fs::read_to_string(&steering)?;
    assert!(text.starts_with("---\ninclusion: always\n---\n\n# Memoria del proyecto"));
    assert!(instructions_present(Agent::Kiro, home.path()));

    fs::write(&steering, "mio")?;
    let second = install_instructions(Agent::Kiro, home.path())?;
    assert!(matches!(second, InstructionOutcome::LeftAlone(_)));
    assert_eq!(fs::read_to_string(&steering)?, "mio");
    Ok(())
}

#[test]
fn kiro_hook_returns_manual_steps() -> TestResult {
    let home = tempfile::tempdir()?;
    let exe = home.path().join(exe_name());
    let outcome = install_session_hook(Agent::Kiro, &exe, home.path(), &OsString::new())?;
    match outcome {
        HookOutcome::ManualSteps(text) => {
            assert!(text.contains("AgentSpawn"));
            assert!(text.contains("\" context"));
        }
        other => panic!("esperaba ManualSteps, llegó {other:?}"),
    }
    assert!(!home.path().join(".kiro").exists());

    let crew = home.path().join(".kiro").join("crew");
    fs::create_dir_all(&crew)?;
    assert_eq!(
        check_session_hook(Agent::Kiro, &exe, home.path(), &OsString::new()),
        HookStatus::Missing
    );
    fs::write(
        crew.join("hooks.json"),
        r#"{"hooks":[{"trigger":"AgentSpawn","command":"memory-tool context"}]}"#,
    )?;
    assert_eq!(
        check_session_hook(Agent::Kiro, &exe, home.path(), &OsString::new()),
        HookStatus::Installed
    );
    Ok(())
}

#[test]
fn install_writes_backup_once() -> TestResult {
    let home = tempfile::tempdir()?;
    let claude = home.path().join(".claude");
    fs::create_dir_all(&claude)?;
    let settings = claude.join("settings.json");
    fs::write(&settings, USER_SETTINGS)?;
    let bin = home.path().join("bin");
    fs::create_dir_all(&bin)?;
    let exe = bin.join(exe_name());
    write_fake_exe(&exe)?;
    let path_var = std::env::join_paths([&bin])?;

    let first = install_session_hook(Agent::ClaudeCode, &exe, home.path(), &path_var)?;
    assert!(matches!(first, HookOutcome::Installed(_)));
    assert_eq!(
        fs::read_to_string(claude.join("settings.json.bak"))?,
        USER_SETTINGS
    );
    assert_eq!(
        check_session_hook(Agent::ClaudeCode, &exe, home.path(), &path_var),
        HookStatus::Installed
    );
    let second = install_session_hook(Agent::ClaudeCode, &exe, home.path(), &path_var)?;
    assert!(matches!(second, HookOutcome::Unchanged(_)));
    assert_eq!(
        fs::read_to_string(claude.join("settings.json.bak"))?,
        USER_SETTINGS
    );

    // instrucciones de Claude
    let r = install_instructions(Agent::ClaudeCode, home.path())?;
    assert!(matches!(r, InstructionOutcome::Written(_)));
    assert!(instructions_present(Agent::ClaudeCode, home.path()));
    let r = install_instructions(Agent::ClaudeCode, home.path())?;
    assert!(matches!(r, InstructionOutcome::Unchanged(_)));

    // sin PATH el comando apunta a otro lado
    let elsewhere = check_session_hook(Agent::ClaudeCode, &exe, home.path(), &OsString::new());
    assert!(matches!(elsewhere, HookStatus::PointsElsewhere(_)));
    let _ = Path::new("");
    Ok(())
}

#[test]
fn malformed_markers_are_refused() {
    let orphan = format!("A\n{BLOCK_START}\nmis notas\n");
    assert!(upsert_managed_block(Some(&orphan), "x").is_err());
    let end_only = format!("A\n{BLOCK_END}\n");
    assert!(upsert_managed_block(Some(&end_only), "x").is_err());
    let reversed = format!("{BLOCK_END}\nz\n{BLOCK_START}\n");
    assert!(upsert_managed_block(Some(&reversed), "x").is_err());
    let pair = format!("{BLOCK_START}\na\n{BLOCK_END}\n");
    let twice = format!("{pair}\n{pair}");
    assert!(upsert_managed_block(Some(&twice), "x").is_err());
}

#[test]
fn orphan_marker_leaves_file_untouched_across_runs() -> TestResult {
    let home = tempfile::tempdir()?;
    let claude = home.path().join(".claude");
    fs::create_dir_all(&claude)?;
    let md = claude.join("CLAUDE.md");
    let original = format!("A\n{BLOCK_START}\nmis notas\n");
    fs::write(&md, &original)?;
    for _ in 0..2 {
        assert!(install_instructions(Agent::ClaudeCode, home.path()).is_err());
        assert_eq!(fs::read_to_string(&md)?, original);
        assert!(!claude.join("CLAUDE.md.bak").exists());
    }
    Ok(())
}

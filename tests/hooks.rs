use memory_tool::infrastructure::agents::{Agent, RemovalOutcome};
use memory_tool::infrastructure::hooks::{
    check_session_hook, hook_command, install_instructions, install_session_hook,
    instructions_present, is_memory_tool_hook, merge_claude_hook, merge_codex_hook,
    remove_claude_hook, remove_codex_hook, remove_managed_block, uninstall_instructions,
    uninstall_session_hook, upsert_managed_block, HookOutcome, HookStatus, InstructionOutcome,
    BLOCK_END, BLOCK_START,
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

// --- uninstall ---------------------------------------------------------------

#[test]
fn claude_hook_removal_undoes_merge() -> TestResult {
    let before: serde_json::Value = serde_json::from_str(USER_SETTINGS)?;
    for command in ["memory-tool context", "\"C:/x y/memory-tool.exe\" context"] {
        let merged = merge_claude_hook(Some(USER_SETTINGS), command)?;
        let removed = remove_claude_hook(&merged)?.ok_or("esperaba un cambio")?;
        let after: serde_json::Value = serde_json::from_str(&removed)?;
        assert_eq!(after, before);
        assert_eq!(keys(&after), keys(&before));
        assert_eq!(keys(&after["hooks"]), ["PreToolUse", "PostToolUse"]);
        assert_eq!(remove_claude_hook(&removed)?, None);
    }
    Ok(())
}

#[test]
fn claude_hook_removal_keeps_other_session_start_hooks() -> TestResult {
    let settings = r#"{
  "hooks": {
    "SessionStart": [
      {"matcher": "startup", "hooks": [{"type": "command", "command": "node a.js"}]},
      {"matcher": "startup|resume", "hooks": [
        {"type": "command", "command": "node b.js"},
        {"type": "command", "command": "memory-tool context"}
      ]},
      {"matcher": "startup|resume|clear|compact", "hooks": [
        {"type": "command", "command": "\"C:/x/memory-tool.exe\" context"}
      ]}
    ]
  }
}"#;
    let removed = remove_claude_hook(settings)?.ok_or("esperaba un cambio")?;
    let v: serde_json::Value = serde_json::from_str(&removed)?;
    let groups = v["hooks"]["SessionStart"].as_array().ok_or("sin lista")?;
    assert_eq!(groups.len(), 2, "{removed}");
    assert_eq!(groups[0]["hooks"][0]["command"], "node a.js");
    assert_eq!(groups[1]["matcher"], "startup|resume");
    assert_eq!(groups[1]["hooks"].as_array().map(Vec::len), Some(1));
    assert_eq!(groups[1]["hooks"][0]["command"], "node b.js");
    Ok(())
}

#[test]
fn hook_removal_without_hook_changes_nothing() -> TestResult {
    assert_eq!(remove_claude_hook("")?, None);
    assert_eq!(remove_claude_hook(USER_SETTINGS)?, None);
    assert_eq!(
        remove_claude_hook(r#"{"hooks":{"SessionStart":[{"hooks":[{"command":"x"}]}]}}"#)?,
        None
    );
    assert_eq!(remove_codex_hook("")?, None);
    assert_eq!(remove_codex_hook("# c\nmodel = \"gpt\"\n")?, None);
    assert_eq!(
        remove_codex_hook(
            "[[hooks.SessionStart]]\nmatcher = \"startup\"\n\n[[hooks.SessionStart.hooks]]\ntype = \"command\"\ncommand = \"otro\"\n"
        )?,
        None
    );
    Ok(())
}

#[test]
fn hook_removal_refuses_what_it_cannot_parse() {
    for bad in [
        "{ nope",
        "[]",
        r#"{"hooks": 1}"#,
        r#"{"hooks": {"SessionStart": {}}}"#,
    ] {
        assert!(remove_claude_hook(bad).is_err(), "{bad}");
    }
    for bad in ["= nope [", "hooks = 1\n", "[hooks]\nSessionStart = 1\n"] {
        assert!(remove_codex_hook(bad).is_err(), "{bad}");
    }
}

#[test]
fn codex_hook_removal_undoes_merge() -> TestResult {
    let original = "# mi config\nmodel = \"gpt\"\n\n[mcp_servers.memory-tool]\ncommand = \"x\" # nota\nargs = [\"mcp\"]\n";
    let merged = merge_codex_hook(Some(original), "memory-tool context")?;
    let removed = remove_codex_hook(&merged)?.ok_or("esperaba un cambio")?;
    assert_eq!(removed, original);
    assert_eq!(remove_codex_hook(&removed)?, None);
    Ok(())
}

#[test]
fn codex_hook_removal_keeps_other_hooks() -> TestResult {
    let toml = "[[hooks.SessionStart]]\nmatcher = \"startup\"\n\n[[hooks.SessionStart.hooks]]\ntype = \"command\"\ncommand = \"otro\" # mio\n\n[[hooks.SessionStart.hooks]]\ntype = \"command\"\ncommand = \"memory-tool context\"\n\n[[hooks.SessionStart]]\nmatcher = \"startup|resume\"\n\n[[hooks.SessionStart.hooks]]\ntype = \"command\"\ncommand = \"\\\"C:/x/memory-tool.exe\\\" context\"\n";
    let removed = remove_codex_hook(toml)?.ok_or("esperaba un cambio")?;
    assert!(!removed.contains("memory-tool"), "{removed}");
    assert!(removed.contains("command = \"otro\" # mio"));
    assert_eq!(removed.matches("[[hooks.SessionStart]]").count(), 1);
    assert_eq!(removed.matches("[[hooks.SessionStart.hooks]]").count(), 1);
    Ok(())
}

#[test]
fn managed_block_removal_restores_user_text() -> TestResult {
    // Archivo que solo tenía el bloque: no queda nada.
    let fresh = upsert_managed_block(None, "uno")?;
    assert_eq!(remove_managed_block(&fresh)?, Some(String::new()));

    // Texto del usuario antes del bloque.
    let with_user = upsert_managed_block(Some("mis notas\n"), "uno")?;
    assert_eq!(
        remove_managed_block(&with_user)?,
        Some("mis notas\n".to_string())
    );

    // Texto antes y después.
    let both = format!("antes\n\n{fresh}despues\n");
    assert_eq!(
        remove_managed_block(&both)?,
        Some("antes\n\ndespues\n".to_string())
    );

    // Sin bloque no hay nada que hacer.
    assert_eq!(remove_managed_block("mis notas\n")?, None);
    assert_eq!(remove_managed_block("")?, None);
    Ok(())
}

#[test]
fn managed_block_removal_refuses_malformed_markers() {
    let orphan = format!("A\n{BLOCK_START}\nmis notas\n");
    assert!(remove_managed_block(&orphan).is_err());
    let end_only = format!("A\n{BLOCK_END}\n");
    assert!(remove_managed_block(&end_only).is_err());
    let reversed = format!("{BLOCK_END}\nz\n{BLOCK_START}\n");
    assert!(remove_managed_block(&reversed).is_err());
    let pair = format!("{BLOCK_START}\na\n{BLOCK_END}\n");
    let twice = format!("{pair}\n{pair}");
    assert!(remove_managed_block(&twice).is_err());
}

#[test]
fn uninstall_hook_and_instructions_restore_claude_files() -> TestResult {
    let home = tempfile::tempdir()?;
    let claude = home.path().join(".claude");
    fs::create_dir_all(&claude)?;
    let settings = claude.join("settings.json");
    fs::write(&settings, USER_SETTINGS)?;
    let md = claude.join("CLAUDE.md");
    fs::write(&md, "mis notas\n")?;
    let bin = home.path().join("bin");
    fs::create_dir_all(&bin)?;
    let exe = bin.join(exe_name());
    write_fake_exe(&exe)?;
    let path_var = std::env::join_paths([&bin])?;
    install_session_hook(Agent::ClaudeCode, &exe, home.path(), &path_var)?;
    install_instructions(Agent::ClaudeCode, home.path())?;

    let hook = uninstall_session_hook(Agent::ClaudeCode, home.path())?;
    assert!(matches!(hook, RemovalOutcome::Removed(_)), "{hook:?}");
    assert_eq!(
        check_session_hook(Agent::ClaudeCode, &exe, home.path(), &path_var),
        HookStatus::Missing
    );
    let before: serde_json::Value = serde_json::from_str(USER_SETTINGS)?;
    let after: serde_json::Value = serde_json::from_str(&fs::read_to_string(&settings)?)?;
    assert_eq!(after, before);
    assert_eq!(
        fs::read_to_string(claude.join("settings.json.bak"))?,
        USER_SETTINGS
    );

    let instructions = uninstall_instructions(Agent::ClaudeCode, home.path())?;
    assert!(
        matches!(instructions, RemovalOutcome::Removed(_)),
        "{instructions:?}"
    );
    assert!(!instructions_present(Agent::ClaudeCode, home.path()));
    assert_eq!(fs::read_to_string(&md)?, "mis notas\n");

    // Segunda vez: nada que quitar.
    let hook = uninstall_session_hook(Agent::ClaudeCode, home.path())?;
    assert!(matches!(hook, RemovalOutcome::NotPresent(_)), "{hook:?}");
    let instructions = uninstall_instructions(Agent::ClaudeCode, home.path())?;
    assert!(
        matches!(instructions, RemovalOutcome::NotPresent(_)),
        "{instructions:?}"
    );
    assert_eq!(fs::read_to_string(&md)?, "mis notas\n");
    Ok(())
}

#[test]
fn uninstall_restores_codex_files() -> TestResult {
    let home = tempfile::tempdir()?;
    let codex = home.path().join(".codex");
    fs::create_dir_all(&codex)?;
    let config = codex.join("config.toml");
    let original = "# mi config\nmodel = \"gpt\"\n";
    fs::write(&config, original)?;
    let exe = home.path().join(exe_name());
    install_session_hook(Agent::Codex, &exe, home.path(), &OsString::new())?;
    install_instructions(Agent::Codex, home.path())?;
    assert!(codex.join("AGENTS.md").exists());

    let hook = uninstall_session_hook(Agent::Codex, home.path())?;
    assert!(matches!(hook, RemovalOutcome::Removed(_)), "{hook:?}");
    assert_eq!(fs::read_to_string(&config)?, original);
    assert_eq!(fs::read_to_string(codex.join("config.toml.bak"))?, original);

    // AGENTS.md lo creó setup y solo tenía el bloque: se borra.
    let instructions = uninstall_instructions(Agent::Codex, home.path())?;
    assert!(
        matches!(instructions, RemovalOutcome::Removed(_)),
        "{instructions:?}"
    );
    assert!(!codex.join("AGENTS.md").exists());
    Ok(())
}

#[test]
fn uninstall_without_files_is_not_present() -> TestResult {
    let home = tempfile::tempdir()?;
    for agent in [Agent::ClaudeCode, Agent::Codex, Agent::Kiro] {
        let hook = uninstall_session_hook(agent, home.path())?;
        assert!(
            matches!(hook, RemovalOutcome::NotPresent(_)),
            "{agent:?}: {hook:?}"
        );
        let instructions = uninstall_instructions(agent, home.path())?;
        assert!(
            matches!(instructions, RemovalOutcome::NotPresent(_)),
            "{agent:?}: {instructions:?}"
        );
    }
    assert_eq!(fs::read_dir(home.path())?.count(), 0);
    Ok(())
}

#[test]
fn uninstall_refuses_invalid_files_untouched() -> TestResult {
    let home = tempfile::tempdir()?;
    let claude = home.path().join(".claude");
    fs::create_dir_all(&claude)?;
    let settings = claude.join("settings.json");
    fs::write(&settings, "{ nope")?;
    let md = claude.join("CLAUDE.md");
    let orphan = format!("A\n{BLOCK_START}\nmis notas\n");
    fs::write(&md, &orphan)?;
    for _ in 0..2 {
        assert!(uninstall_session_hook(Agent::ClaudeCode, home.path()).is_err());
        assert_eq!(fs::read_to_string(&settings)?, "{ nope");
        assert!(!claude.join("settings.json.bak").exists());
        assert!(uninstall_instructions(Agent::ClaudeCode, home.path()).is_err());
        assert_eq!(fs::read_to_string(&md)?, orphan);
        assert!(!claude.join("CLAUDE.md.bak").exists());
    }
    Ok(())
}

#[test]
fn kiro_steering_is_deleted_only_if_untouched() -> TestResult {
    let home = tempfile::tempdir()?;
    let steering = home
        .path()
        .join(".kiro")
        .join("steering")
        .join("memory-tool.md");
    install_instructions(Agent::Kiro, home.path())?;
    let out = uninstall_instructions(Agent::Kiro, home.path())?;
    assert!(matches!(out, RemovalOutcome::Removed(_)), "{out:?}");
    assert!(!steering.exists());

    // Editado por el usuario: se deja como está.
    install_instructions(Agent::Kiro, home.path())?;
    let edited = format!("{}\nmi regla\n", fs::read_to_string(&steering)?);
    fs::write(&steering, &edited)?;
    let out = uninstall_instructions(Agent::Kiro, home.path())?;
    assert!(matches!(out, RemovalOutcome::LeftAlone(_)), "{out:?}");
    assert_eq!(fs::read_to_string(&steering)?, edited);
    Ok(())
}

#[test]
fn kiro_hook_uninstall_gives_manual_steps_when_present() -> TestResult {
    let home = tempfile::tempdir()?;
    let crew = home.path().join(".kiro").join("crew");
    fs::create_dir_all(&crew)?;
    let hooks = crew.join("hooks.json");
    let text = r#"{"hooks":[{"trigger":"AgentSpawn","command":"memory-tool context"}]}"#;
    fs::write(&hooks, text)?;
    match uninstall_session_hook(Agent::Kiro, home.path())? {
        RemovalOutcome::ManualSteps(steps) => assert!(steps.contains("AgentSpawn"), "{steps}"),
        other => panic!("esperaba ManualSteps, llegó {other:?}"),
    }
    assert_eq!(fs::read_to_string(&hooks)?, text);
    Ok(())
}

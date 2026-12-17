use serde_json::{json, Value};
use std::io::Write;
use std::process::{Command, Output, Stdio};

type TestResult = Result<(), Box<dyn std::error::Error>>;

const MODELS_MISSING: &str =
    "los modelos no están descargados: ejecuta \"memory-tool setup <agente>\" o \"memory-tool doctor\"";

fn command(home: &std::path::Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_memory-tool"));
    cmd.env("MEMORY_TOOL_HOME", home)
        .env_remove("HF_HOME")
        .env_remove("MEMORY_TOOL_PROJECT");
    cmd
}

fn run_mcp(
    home: &std::path::Path,
    messages: &[Value],
) -> Result<Output, Box<dyn std::error::Error>> {
    let mut child = command(home)
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    {
        let mut stdin = child.stdin.take().ok_or("stdin unavailable")?;
        for message in messages {
            writeln!(stdin, "{message}")?;
        }
    }
    Ok(child.wait_with_output()?)
}

#[test]
fn mcp_stdout_is_only_json_rpc() -> TestResult {
    let home = tempfile::tempdir()?;
    let output = run_mcp(
        home.path(),
        &[
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}}),
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
        ],
    )?;
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout)?;
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines.len(), 2, "unexpected stdout: {stdout}");
    let initialize: Value = serde_json::from_str(lines[0])?;
    assert_eq!(initialize["id"], 1);
    assert_eq!(initialize["result"]["protocolVersion"], "2025-06-18");
    let tools: Value = serde_json::from_str(lines[1])?;
    assert_eq!(tools["id"], 2);
    assert_eq!(tools["result"]["tools"][1]["name"], "memory_search");
    Ok(())
}

#[test]
fn mcp_without_models_reports_setup() -> TestResult {
    let home = tempfile::tempdir()?;
    let output = run_mcp(
        home.path(),
        &[
            json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {
                "name": "memory_store",
                "arguments": {"project_id": "p", "content": "hola"}
            }}),
        ],
    )?;
    let stdout = String::from_utf8(output.stdout)?;
    let response: Value = serde_json::from_str(stdout.lines().next().ok_or("no response")?)?;
    assert_eq!(response["result"]["isError"], true);
    assert_eq!(response["result"]["content"][0]["text"], MODELS_MISSING);
    assert!(!home.path().join("models").exists());
    Ok(())
}

#[test]
fn search_cli_without_models_fails_cleanly() -> TestResult {
    let home = tempfile::tempdir()?;
    let output = command(home.path())
        .args(["search", "hola", "--project", "p"])
        .output()?;
    assert!(!output.status.success());
    assert!(String::from_utf8(output.stderr)?.contains("memory-tool setup"));
    Ok(())
}

#[test]
fn doctor_reports_missing_models() -> TestResult {
    let home = tempfile::tempdir()?;
    let output = command(home.path())
        .arg("doctor")
        .env("HOME", home.path())
        .env("USERPROFILE", home.path())
        .output()?;
    assert!(!output.status.success());
    let stdout = String::from_utf8(output.stdout)?;
    assert!(stdout.contains("OK"), "{stdout}");
    assert!(stdout.contains("FALLA"), "{stdout}");
    assert!(stdout.contains("base de datos"), "{stdout}");
    assert!(stdout.contains("modelos"), "{stdout}");
    assert!(!home.path().join("models").exists());
    Ok(())
}

#[test]
fn help_lists_commands() -> TestResult {
    let home = tempfile::tempdir()?;
    let output = command(home.path()).arg("--help").output()?;
    let stdout = String::from_utf8(output.stdout)?;
    for name in ["mcp", "setup", "doctor", "store", "search"] {
        assert!(stdout.contains(name), "falta {name}: {stdout}");
    }
    Ok(())
}

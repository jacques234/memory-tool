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

fn seed(
    home: &std::path::Path,
    items: &[(&str, memory_tool::domain::models::Kind, &str)],
) -> TestResult {
    use memory_tool::infrastructure::models::{EMBEDDING_DIMENSION, EMBEDDING_MODEL_ID};
    use memory_tool::infrastructure::paths::db_path;
    use memory_tool::infrastructure::store::Store;
    let mut store = Store::open(&db_path(home), EMBEDDING_MODEL_ID, EMBEDDING_DIMENSION)?;
    for (project, kind, content) in items {
        let now = chrono::Utc::now().to_rfc3339();
        let memory = memory_tool::domain::models::Memory {
            id: uuid::Uuid::new_v4().to_string(),
            project_id: (*project).to_string(),
            kind: *kind,
            content: (*content).to_string(),
            metadata: json!({}),
            created_at: now.clone(),
            updated_at: now,
        };
        let mut v = vec![0.0_f32; EMBEDDING_DIMENSION];
        v[0] = 1.0;
        store.insert_memory(&memory, &[((*content).to_string(), v)])?;
    }
    Ok(())
}

#[test]
fn list_without_database_says_empty() -> TestResult {
    let home = tempfile::tempdir()?;
    let output = command(home.path())
        .args(["list", "--project", "x"])
        .output()?;
    assert!(output.status.success());
    assert_eq!(String::from_utf8(output.stdout)?.trim(), "No hay memorias.");
    assert!(!memory_tool::infrastructure::paths::db_path(home.path()).exists());
    Ok(())
}

#[test]
fn export_without_models_works() -> TestResult {
    use memory_tool::domain::models::Kind;
    let home = tempfile::tempdir()?;
    seed(home.path(), &[("x", Kind::Decision, "algo")])?;
    let file = home.path().join("out.json");
    let output = command(home.path()).arg("export").arg(&file).output()?;
    assert!(output.status.success(), "{output:?}");
    let value: Value = serde_json::from_str(&std::fs::read_to_string(&file)?)?;
    assert_eq!(value["format"], "memory-tool-export");
    assert_eq!(value["memories"].as_array().map(Vec::len), Some(1));
    let stdout = String::from_utf8(output.stdout)?;
    assert!(stdout.starts_with("exportadas 1 memorias a "), "{stdout}");
    Ok(())
}

#[test]
fn export_without_database_writes_empty_list() -> TestResult {
    let home = tempfile::tempdir()?;
    let file = home.path().join("out.json");
    let output = command(home.path()).arg("export").arg(&file).output()?;
    assert!(output.status.success());
    let value: Value = serde_json::from_str(&std::fs::read_to_string(&file)?)?;
    assert_eq!(value["memories"].as_array().map(Vec::len), Some(0));
    Ok(())
}

#[test]
fn import_without_models_fails_with_models_missing() -> TestResult {
    let home = tempfile::tempdir()?;
    let file = home.path().join("in.json");
    std::fs::write(
        &file,
        json!({"format": "memory-tool-export", "version": 1, "exported_at": "x", "memories": [{
            "id": "i1", "project_id": "p", "kind": "project", "content": "hola",
            "metadata": {}, "created_at": "2026-01-01T00:00:00+00:00",
            "updated_at": "2026-01-01T00:00:00+00:00"
        }]})
        .to_string(),
    )?;
    let output = command(home.path()).arg("import").arg(&file).output()?;
    assert!(!output.status.success());
    let stderr = String::from_utf8(output.stderr)?;
    assert!(stderr.contains(MODELS_MISSING), "{stderr}");
    Ok(())
}

#[test]
fn list_shows_kind_and_short_id() -> TestResult {
    use memory_tool::domain::models::Kind;
    let home = tempfile::tempdir()?;
    let long = format!("{}\nsegunda línea", "é".repeat(150));
    seed(
        home.path(),
        &[("x", Kind::Decision, &long), ("x", Kind::Gotcha, "corto")],
    )?;
    let run = |args: &[&str]| -> Result<String, Box<dyn std::error::Error>> {
        let output = command(home.path()).arg("list").args(args).output()?;
        assert!(output.status.success(), "{output:?}");
        Ok(String::from_utf8(output.stdout)?)
    };
    let out = run(&["--project", "x"])?;
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 2, "{out}");
    let long_line = lines
        .iter()
        .find(|l| l.contains("decision"))
        .ok_or("no decision")?;
    let cols: Vec<&str> = long_line.splitn(4, "  ").collect();
    assert_eq!(cols[0].chars().count(), 8);
    assert_eq!(cols[1], today);
    assert_eq!(cols[2], "decision");
    assert_eq!(cols[3], format!("{}…", "é".repeat(100)));
    let filtered = run(&["--project", "x", "--kind", "decision"])?;
    assert_eq!(filtered.lines().count(), 1);
    let all = run(&["--all"])?;
    assert!(all.lines().all(|l| l.contains("  x  ")), "{all}");
    let bad = command(home.path())
        .args(["list", "--all", "--kind", "nota"])
        .output()?;
    assert!(!bad.status.success());
    Ok(())
}

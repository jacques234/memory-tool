mod common;

use common::{service, TestError};
use memory_tool::domain::error::MemoryError;
use memory_tool::mcp::{run_stdio, McpServer};
use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;

fn server_with(cwd: PathBuf) -> Result<(tempfile::TempDir, McpServer), TestError> {
    let (dir, svc) = service(None)?;
    Ok((dir, McpServer::new(Ok(svc), cwd, None)))
}

fn server() -> Result<(tempfile::TempDir, McpServer), TestError> {
    let cwd = tempfile::tempdir()?;
    let path = cwd.path().to_path_buf();
    let (dir, server) = server_with(path)?;
    // Keep the cwd alive by leaking nothing: the path is only used for resolution.
    drop(cwd);
    Ok((dir, server))
}

fn call(server: &mut McpServer, message: Value) -> Result<Value, TestError> {
    let response = server
        .handle_message(&message.to_string())
        .ok_or("expected a response")?;
    Ok(serde_json::from_str(&response)?)
}

fn tool_call(server: &mut McpServer, name: &str, arguments: Value) -> Result<Value, TestError> {
    call(
        server,
        json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {
            "name": name, "arguments": arguments
        }}),
    )
}

fn text_of(response: &Value) -> Result<&str, TestError> {
    Ok(response["result"]["content"][0]["text"]
        .as_str()
        .ok_or("text expected")?)
}

#[test]
fn test_initialize_negotiates_version_and_advertises_tools() -> Result<(), TestError> {
    let (_dir, mut server) = server()?;
    for version in ["2025-06-18", "2025-03-26", "2024-11-05"] {
        let response = call(
            &mut server,
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
                "protocolVersion": version,
                "capabilities": {},
                "clientInfo": {"name": "test", "version": "0"}
            }}),
        )?;
        assert_eq!(response["jsonrpc"], "2.0");
        assert_eq!(response["id"], 1);
        assert_eq!(response["result"]["protocolVersion"], version);
        assert!(response["result"]["capabilities"]["tools"].is_object());
        assert_eq!(response["result"]["serverInfo"]["name"], "memory-tool");
    }
    let unknown = call(
        &mut server,
        json!({"jsonrpc": "2.0", "id": 2, "method": "initialize", "params": {"protocolVersion": "1999-01-01"}}),
    )?;
    assert_eq!(unknown["result"]["protocolVersion"], "2025-06-18");
    Ok(())
}

#[test]
fn test_tools_list_has_three_tools() -> Result<(), TestError> {
    let (_dir, mut server) = server()?;
    let response = call(
        &mut server,
        json!({"jsonrpc": "2.0", "id": "a", "method": "tools/list"}),
    )?;
    assert_eq!(response["id"], "a");
    let tools = response["result"]["tools"]
        .as_array()
        .ok_or("tools must be an array")?;
    let names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
    assert_eq!(names, ["memory_store", "memory_search", "memory_delete"]);
    for tool in tools {
        assert_eq!(tool["inputSchema"]["type"], "object");
        let required = tool["inputSchema"]["required"]
            .as_array()
            .ok_or("required must be an array")?;
        assert!(!required.iter().any(|r| r == "project_id"));
    }
    assert_eq!(tools[2]["inputSchema"]["required"], json!(["id"]));
    assert_eq!(
        tools[1]["inputSchema"]["properties"]["limit"]["default"],
        10
    );
    Ok(())
}

#[test]
fn test_store_then_search_roundtrip() -> Result<(), TestError> {
    let (_dir, mut server) = server()?;
    let stored = tool_call(
        &mut server,
        "memory_store",
        json!({"project_id": "proyecto-A", "content": "the deploy uses blue green releases", "metadata": {"source": "notes"}}),
    )?;
    assert_eq!(stored["result"]["isError"], false);
    assert_eq!(stored["result"]["content"][0]["type"], "text");
    let memory: Value = serde_json::from_str(text_of(&stored)?)?;
    let mut keys: Vec<&String> = memory.as_object().ok_or("object")?.keys().collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            "content",
            "created_at",
            "id",
            "kind",
            "metadata",
            "project_id",
            "updated_at"
        ]
    );
    assert_eq!(memory["project_id"], "proyecto-A");
    assert_eq!(memory["metadata"], json!({"source": "notes"}));

    let found = tool_call(
        &mut server,
        "memory_search",
        json!({"project_id": "proyecto-A", "query": "the deploy uses blue green releases"}),
    )?;
    assert_eq!(found["result"]["isError"], false);
    let body: Value = serde_json::from_str(text_of(&found)?)?;
    assert_eq!(body["project_id"], "proyecto-A");
    let results = body["results"].as_array().ok_or("results array")?;
    assert_eq!(results.len(), 1);
    assert_eq!(results[0]["id"], memory["id"]);
    assert!(results[0]["score"].is_number());
    assert!(results[0].get("embedding").is_none());

    let empty = tool_call(
        &mut server,
        "memory_search",
        json!({"project_id": "otro", "query": "the deploy uses blue green releases"}),
    )?;
    let body: Value = serde_json::from_str(text_of(&empty)?)?;
    assert_eq!(body["project_id"], "otro");
    assert_eq!(body["results"], json!([]));
    Ok(())
}

#[test]
fn test_project_resolved_from_git_root() -> Result<(), TestError> {
    let repo = tempfile::tempdir()?;
    let root = repo.path().join("repo-x");
    fs::create_dir_all(root.join(".git"))?;
    let nested = root.join("src");
    fs::create_dir_all(&nested)?;
    let (_dir, mut server) = server_with(nested)?;
    let stored = tool_call(&mut server, "memory_store", json!({"content": "hello"}))?;
    assert_eq!(stored["result"]["isError"], false);
    let memory: Value = serde_json::from_str(text_of(&stored)?)?;
    assert_eq!(memory["project_id"], "repo-x");
    Ok(())
}

#[test]
fn test_unresolved_project_is_tool_error() -> Result<(), TestError> {
    let cwd = tempfile::tempdir()?;
    let (_dir, mut server) = server_with(cwd.path().to_path_buf())?;
    let response = tool_call(&mut server, "memory_store", json!({"content": "hello"}))?;
    assert_eq!(response["result"]["isError"], true);
    assert_eq!(
        text_of(&response)?,
        MemoryError::ProjectUnresolved.to_string()
    );
    Ok(())
}

#[test]
fn test_service_error_is_tool_error_not_crash() -> Result<(), TestError> {
    let mut server = McpServer::new(Err(MemoryError::ModelsMissing), PathBuf::from("."), None);
    let init = call(
        &mut server,
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}),
    )?;
    assert!(init["result"].is_object());
    let list = call(
        &mut server,
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
    )?;
    assert_eq!(list["result"]["tools"].as_array().map(Vec::len), Some(3));
    let response = tool_call(
        &mut server,
        "memory_search",
        json!({"project_id": "p", "query": "q"}),
    )?;
    assert_eq!(response["result"]["isError"], true);
    assert_eq!(text_of(&response)?, MemoryError::ModelsMissing.to_string());
    Ok(())
}

#[test]
fn test_delete_tool() -> Result<(), TestError> {
    let (_dir, mut server) = server()?;
    let stored = tool_call(
        &mut server,
        "memory_store",
        json!({"project_id": "p", "content": "to delete"}),
    )?;
    let memory: Value = serde_json::from_str(text_of(&stored)?)?;
    let deleted = tool_call(&mut server, "memory_delete", json!({"id": memory["id"]}))?;
    assert_eq!(deleted["result"]["isError"], false);
    let body: Value = serde_json::from_str(text_of(&deleted)?)?;
    assert_eq!(body, json!({"deleted": true}));
    let again = tool_call(&mut server, "memory_delete", json!({"id": memory["id"]}))?;
    let body: Value = serde_json::from_str(text_of(&again)?)?;
    assert_eq!(body, json!({"deleted": false}));
    Ok(())
}

#[test]
fn test_invalid_tool_calls_return_invalid_params() -> Result<(), TestError> {
    let (_dir, mut server) = server()?;
    let unknown = tool_call(&mut server, "memory_unknown", json!({}))?;
    assert_eq!(unknown["error"]["code"], -32602);
    let missing = tool_call(&mut server, "memory_store", json!({"project_id": "p"}))?;
    assert_eq!(missing["id"], 1);
    assert_eq!(missing["error"]["code"], -32602);
    Ok(())
}

#[test]
fn test_protocol_errors_and_notifications() -> Result<(), TestError> {
    let (_dir, mut server) = server()?;
    let unknown = call(
        &mut server,
        json!({"jsonrpc": "2.0", "id": 8, "method": "resources/list"}),
    )?;
    assert_eq!(unknown["error"]["code"], -32601);
    let ping = call(
        &mut server,
        json!({"jsonrpc": "2.0", "id": 9, "method": "ping"}),
    )?;
    assert_eq!(ping["result"], json!({}));
    let notification = server.handle_message(
        &json!({"jsonrpc": "2.0", "method": "notifications/initialized"}).to_string(),
    );
    assert!(notification.is_none());
    let parse = server.handle_message("{not json").ok_or("response")?;
    let parse: Value = serde_json::from_str(&parse)?;
    assert_eq!(parse["error"]["code"], -32700);
    assert!(parse["id"].is_null());
    let invalid = server.handle_message("[1, 2]").ok_or("response")?;
    let invalid: Value = serde_json::from_str(&invalid)?;
    assert_eq!(invalid["error"]["code"], -32600);
    Ok(())
}

#[test]
fn test_run_stdio_writes_one_line_per_response() -> Result<(), TestError> {
    let (_dir, server) = server()?;
    let input = format!(
        "{}\n\n{}\n{}\n",
        json!({"jsonrpc": "2.0", "id": 1, "method": "ping"}),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
    );
    let mut output = Vec::new();
    run_stdio(server, input.as_bytes(), &mut output)?;
    let output = String::from_utf8(output)?;
    let lines: Vec<&str> = output.lines().collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(serde_json::from_str::<Value>(lines[0])?["id"], 1);
    assert_eq!(serde_json::from_str::<Value>(lines[1])?["id"], 2);
    Ok(())
}

#[test]
fn test_run_stdio_survives_invalid_utf8_line() -> Result<(), TestError> {
    let (_dir, server) = server()?;
    let mut input: Vec<u8> =
        b"{\"jsonrpc\": \"2.0\", \"id\": 1, \"method\": \"ping\", \"x\": \"\xff\xfe\"}\n".to_vec();
    input.extend_from_slice(
        format!(
            "{}\r\n",
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"})
        )
        .as_bytes(),
    );
    let mut output = Vec::new();
    run_stdio(server, input.as_slice(), &mut output)?;
    let output = String::from_utf8(output)?;
    let lines: Vec<&str> = output.lines().collect();
    assert_eq!(lines.len(), 2, "{output}");
    let parse: Value = serde_json::from_str(lines[0])?;
    assert_eq!(parse["error"]["code"], -32700);
    assert!(parse["id"].is_null());
    let list: Value = serde_json::from_str(lines[1])?;
    assert_eq!(list["id"], 2);
    assert_eq!(list["result"]["tools"].as_array().map(Vec::len), Some(3));
    Ok(())
}

#[test]
fn test_delete_schema_only_takes_id() -> Result<(), TestError> {
    let (_dir, mut server) = server()?;
    let response = call(
        &mut server,
        json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}),
    )?;
    let delete = &response["result"]["tools"][2];
    assert_eq!(delete["name"], "memory_delete");
    let properties: Vec<&String> = delete["inputSchema"]["properties"]
        .as_object()
        .ok_or("properties must be an object")?
        .keys()
        .collect();
    assert_eq!(properties, ["id"]);
    Ok(())
}

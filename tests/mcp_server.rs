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
fn test_tools_list_has_four_tools() -> Result<(), TestError> {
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
    assert_eq!(
        names,
        [
            "memory_store",
            "memory_search",
            "memory_delete",
            "memory_update"
        ]
    );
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
            "status",
            "stored",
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
    assert_eq!(list["result"]["tools"].as_array().map(Vec::len), Some(4));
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
    assert_eq!(list["result"]["tools"].as_array().map(Vec::len), Some(4));
    Ok(())
}

#[test]
fn delete_schema_takes_id_and_permanent() -> Result<(), TestError> {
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
    assert_eq!(properties, ["id", "permanent"]);
    Ok(())
}

const KINDS: [&str; 5] = ["project", "decision", "gotcha", "command", "preference"];

fn tools_list(server: &mut McpServer) -> Result<Value, TestError> {
    let response = call(
        server,
        json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}),
    )?;
    Ok(response["result"]["tools"].clone())
}

fn body_of(response: &Value) -> Result<Value, TestError> {
    Ok(serde_json::from_str(text_of(response)?)?)
}

#[test]
fn tools_list_has_update_and_kind() -> Result<(), TestError> {
    let (_dir, mut server) = server()?;
    let tools = tools_list(&mut server)?;
    let find = |name: &str| {
        tools
            .as_array()
            .and_then(|t| t.iter().find(|x| x["name"] == name))
    };
    let store = find("memory_store").ok_or("store")?;
    let search = find("memory_search").ok_or("search")?;
    let update = find("memory_update").ok_or("update")?;
    for tool in [store, search, update] {
        assert_eq!(
            tool["inputSchema"]["properties"]["kind"]["enum"],
            json!(KINDS)
        );
    }
    assert_eq!(
        store["inputSchema"]["properties"]["force"]["type"],
        "boolean"
    );
    assert_eq!(update["inputSchema"]["required"], json!(["id"]));
    for key in ["id", "content", "kind", "metadata"] {
        assert!(update["inputSchema"]["properties"][key].is_object());
    }
    assert_eq!(
        update["description"],
        "Edit an existing memory by id: fix its text, kind or metadata, flag it as rejected, restore it, or make it global. When the fact itself changed, use memory_store with supersedes so the old version is kept as history."
    );
    Ok(())
}

#[test]
fn store_success_has_stored_true() -> Result<(), TestError> {
    let (_dir, mut server) = server()?;
    let response = tool_call(
        &mut server,
        "memory_store",
        json!({"project_id": "p", "content": "uses cargo nextest", "kind": "command"}),
    )?;
    let body = body_of(&response)?;
    assert_eq!(body["stored"], true);
    assert!(body["id"].is_string());
    assert_eq!(body["kind"], "command");
    Ok(())
}

#[test]
fn store_reports_duplicate() -> Result<(), TestError> {
    let (_dir, mut server) = server()?;
    let long = "é".repeat(400);
    let args = json!({"project_id": "p", "content": long});
    let first = body_of(&tool_call(&mut server, "memory_store", args.clone())?)?;
    let second = tool_call(&mut server, "memory_store", args.clone())?;
    assert_eq!(second["result"]["isError"], false);
    let body = body_of(&second)?;
    assert_eq!(body["stored"], false);
    assert_eq!(body["duplicate_of"]["id"], first["id"]);
    assert_eq!(body["duplicate_of"]["kind"], "project");
    let shown = body["duplicate_of"]["content"].as_str().ok_or("content")?;
    assert_eq!(shown.chars().count(), 300);
    assert!(body["duplicate_of"]["similarity"].is_number());
    assert_eq!(
        body["hint"],
        "Ya existe una memoria muy parecida. Si el hecho cambió, vuelve a guardar con supersedes y ese id para reemplazarla; si solo corriges el texto, usa memory_update; si es distinta, vuelve a llamar con force: true."
    );
    let mut forced = args;
    forced["force"] = json!(true);
    let third = body_of(&tool_call(&mut server, "memory_store", forced)?)?;
    assert_eq!(third["stored"], true);
    Ok(())
}

#[test]
fn update_tool_changes_memory() -> Result<(), TestError> {
    let (_dir, mut server) = server()?;
    let stored = body_of(&tool_call(
        &mut server,
        "memory_store",
        json!({"project_id": "p", "content": "old fact about caching"}),
    )?)?;
    let updated = tool_call(
        &mut server,
        "memory_update",
        json!({"id": stored["id"], "content": "brand new fact about queues", "kind": "decision"}),
    )?;
    assert_eq!(updated["result"]["isError"], false);
    let memory = body_of(&updated)?;
    assert_eq!(memory["content"], "brand new fact about queues");
    assert_eq!(memory["kind"], "decision");
    let found = body_of(&tool_call(
        &mut server,
        "memory_search",
        json!({"project_id": "p", "query": "brand new fact about queues", "kind": "decision"}),
    )?)?;
    assert_eq!(found["results"][0]["id"], stored["id"]);

    let nothing = tool_call(&mut server, "memory_update", json!({"id": stored["id"]}))?;
    assert_eq!(nothing["result"]["isError"], true);
    let missing = tool_call(
        &mut server,
        "memory_update",
        json!({"id": "nope", "content": "x"}),
    )?;
    assert_eq!(missing["result"]["isError"], true);
    Ok(())
}

#[test]
fn invalid_kind_is_tool_error() -> Result<(), TestError> {
    let (_dir, mut server) = server()?;
    let response = tool_call(
        &mut server,
        "memory_store",
        json!({"project_id": "p", "content": "x y z", "kind": "nota"}),
    )?;
    assert_eq!(response["result"]["isError"], true);
    let text = text_of(&response)?;
    for kind in KINDS {
        assert!(text.contains(kind), "{text}");
    }
    Ok(())
}

#[test]
fn search_results_have_kind_and_updated_at() -> Result<(), TestError> {
    let (_dir, mut server) = server()?;
    tool_call(
        &mut server,
        "memory_store",
        json!({"project_id": "p", "content": "port 8080 is taken", "kind": "gotcha"}),
    )?;
    let found = body_of(&tool_call(
        &mut server,
        "memory_search",
        json!({"project_id": "p", "query": "port 8080 is taken"}),
    )?)?;
    assert_eq!(found["results"][0]["kind"], "gotcha");
    assert!(found["results"][0]["updated_at"].is_string());
    Ok(())
}

fn property_names(tool: &Value) -> Result<Vec<String>, TestError> {
    Ok(tool["inputSchema"]["properties"]
        .as_object()
        .ok_or("properties must be an object")?
        .keys()
        .cloned()
        .collect())
}

#[test]
fn tools_list_describes_the_lifecycle_arguments() -> Result<(), TestError> {
    let (_dir, mut server) = server()?;
    let tools = tools_list(&mut server)?;
    let has = |index: usize, name: &str| -> Result<bool, TestError> {
        Ok(property_names(&tools[index])?.iter().any(|p| p == name))
    };
    assert!(has(0, "supersedes")?);
    assert!(has(0, "rejected")?);
    assert!(has(1, "include_superseded")?);
    assert!(has(3, "rejected")?);
    assert!(has(3, "restore")?);
    Ok(())
}

#[test]
fn store_with_supersedes_replaces_the_old_memory() -> Result<(), TestError> {
    let (_dir, mut server) = server()?;
    let old = body_of(&tool_call(
        &mut server,
        "memory_store",
        json!({"project_id": "p", "content": "the payments queue uses sqs"}),
    )?)?;
    assert_eq!(old["status"], "active");
    let short: String = old["id"].as_str().ok_or("id")?.chars().take(8).collect();
    let new = body_of(&tool_call(
        &mut server,
        "memory_store",
        json!({"project_id": "p", "content": "the payments queue moved to kafka", "supersedes": short}),
    )?)?;
    assert_eq!(new["stored"], true);
    assert_eq!(new["supersedes"], old["id"]);

    let found = body_of(&tool_call(
        &mut server,
        "memory_search",
        json!({"project_id": "p", "query": "payments queue"}),
    )?)?;
    let ids: Vec<&Value> = found["results"]
        .as_array()
        .ok_or("results")?
        .iter()
        .map(|r| &r["id"])
        .collect();
    assert_eq!(ids, vec![&new["id"]]);

    let history = body_of(&tool_call(
        &mut server,
        "memory_search",
        json!({"project_id": "p", "query": "payments queue", "include_superseded": true}),
    )?)?;
    let replaced = history["results"]
        .as_array()
        .ok_or("results")?
        .iter()
        .find(|r| r["id"] == old["id"])
        .ok_or("the replaced memory must show up in the history")?;
    assert_eq!(replaced["status"], "superseded");
    assert_eq!(replaced["superseded_by"], new["id"]);
    Ok(())
}

#[test]
fn supersedes_an_unknown_memory_is_a_tool_error() -> Result<(), TestError> {
    let (_dir, mut server) = server()?;
    let response = tool_call(
        &mut server,
        "memory_store",
        json!({"project_id": "p", "content": "anything", "supersedes": "no-such-id"}),
    )?;
    assert_eq!(response["result"]["isError"], true);
    Ok(())
}

#[test]
fn rejected_is_stored_and_shown_only_when_true() -> Result<(), TestError> {
    let (_dir, mut server) = server()?;
    let plain = body_of(&tool_call(
        &mut server,
        "memory_store",
        json!({"project_id": "p", "content": "the payments queue uses sqs"}),
    )?)?;
    assert!(plain.get("rejected").is_none());
    let rejected = body_of(&tool_call(
        &mut server,
        "memory_store",
        json!({"project_id": "p", "content": "kafka was evaluated for the payments queue", "rejected": true}),
    )?)?;
    assert_eq!(rejected["rejected"], true);

    let found = body_of(&tool_call(
        &mut server,
        "memory_search",
        json!({"project_id": "p", "query": "payments queue"}),
    )?)?;
    let results = found["results"].as_array().ok_or("results")?;
    assert_eq!(results.len(), 2);
    assert_eq!(results[0]["id"], plain["id"]);
    assert_eq!(results[1]["rejected"], true);

    let cleared = body_of(&tool_call(
        &mut server,
        "memory_update",
        json!({"id": rejected["id"], "rejected": false}),
    )?)?;
    assert!(cleared.get("rejected").is_none());
    Ok(())
}

#[test]
fn delete_sends_to_the_trash_and_update_restores() -> Result<(), TestError> {
    let (_dir, mut server) = server()?;
    let stored = body_of(&tool_call(
        &mut server,
        "memory_store",
        json!({"project_id": "p", "content": "alpha deploy guide"}),
    )?)?;
    let search = json!({"project_id": "p", "query": "alpha deploy guide"});
    let deleted = body_of(&tool_call(
        &mut server,
        "memory_delete",
        json!({"id": stored["id"]}),
    )?)?;
    assert_eq!(deleted, json!({"deleted": true}));
    let found = body_of(&tool_call(&mut server, "memory_search", search.clone())?)?;
    assert_eq!(found["results"], json!([]));

    let restored = body_of(&tool_call(
        &mut server,
        "memory_update",
        json!({"id": stored["id"], "restore": true}),
    )?)?;
    assert_eq!(restored["status"], "active");
    let found = body_of(&tool_call(&mut server, "memory_search", search)?)?;
    assert_eq!(found["results"][0]["id"], stored["id"]);
    Ok(())
}

#[test]
fn permanent_delete_cannot_be_restored() -> Result<(), TestError> {
    let (_dir, mut server) = server()?;
    let stored = body_of(&tool_call(
        &mut server,
        "memory_store",
        json!({"project_id": "p", "content": "a secret that slipped in"}),
    )?)?;
    let deleted = body_of(&tool_call(
        &mut server,
        "memory_delete",
        json!({"id": stored["id"], "permanent": true}),
    )?)?;
    assert_eq!(deleted, json!({"deleted": true}));
    let restore = tool_call(
        &mut server,
        "memory_update",
        json!({"id": stored["id"], "restore": true}),
    )?;
    assert_eq!(restore["result"]["isError"], true);
    Ok(())
}

#[test]
fn tools_list_describes_the_scope_argument() -> Result<(), TestError> {
    let (_dir, mut server) = server()?;
    let tools = tools_list(&mut server)?;
    let scope = |index: usize| tools[index]["inputSchema"]["properties"]["scope"].clone();
    assert_eq!(scope(0)["enum"], json!(["project", "global"]));
    assert_eq!(scope(1)["enum"], json!(["project", "global"]));
    assert_eq!(scope(3)["enum"], json!(["global"]));
    assert!(scope(2).is_null(), "memory_delete takes no scope");
    for index in [0, 1, 3] {
        assert!(scope(index)["description"].is_string());
    }
    Ok(())
}

#[test]
fn global_store_needs_no_project_and_shows_up_in_every_project() -> Result<(), TestError> {
    // The server runs outside a git repository: no project can be inferred.
    let (_dir, mut server) = server()?;
    let stored = tool_call(
        &mut server,
        "memory_store",
        json!({"content": "the user wants conventional commits", "scope": "global", "kind": "preference"}),
    )?;
    assert_eq!(stored["result"]["isError"], false, "{stored}");
    let memory = body_of(&stored)?;
    assert_eq!(memory["stored"], true);
    assert_eq!(memory["scope"], "global");
    assert_eq!(memory["project_id"], "@global");

    let local = body_of(&tool_call(
        &mut server,
        "memory_store",
        json!({"project_id": "repo-a", "content": "commits in repo-a are squashed"}),
    )?)?;
    assert!(local.get("scope").is_none(), "{local}");

    let found = body_of(&tool_call(
        &mut server,
        "memory_search",
        json!({"project_id": "repo-a", "query": "commits"}),
    )?)?;
    assert_eq!(found["project_id"], "repo-a");
    let results = found["results"].as_array().ok_or("results array")?;
    assert_eq!(results.len(), 2);
    for hit in results {
        if hit["id"] == memory["id"] {
            assert_eq!(hit["scope"], "global");
        } else {
            assert!(hit.get("scope").is_none(), "{hit}");
        }
    }

    let elsewhere = body_of(&tool_call(
        &mut server,
        "memory_search",
        json!({"project_id": "repo-b", "query": "conventional commits"}),
    )?)?;
    assert_eq!(elsewhere["results"][0]["id"], memory["id"]);
    Ok(())
}

#[test]
fn search_with_global_scope_returns_only_global_memories() -> Result<(), TestError> {
    let (_dir, mut server) = server()?;
    let global = body_of(&tool_call(
        &mut server,
        "memory_store",
        json!({"content": "the user wants conventional commits", "scope": "global"}),
    )?)?;
    tool_call(
        &mut server,
        "memory_store",
        json!({"project_id": "repo-a", "content": "commits in repo-a are squashed"}),
    )?;
    let found = body_of(&tool_call(
        &mut server,
        "memory_search",
        json!({"query": "commits", "scope": "global"}),
    )?)?;
    let results = found["results"].as_array().ok_or("results array")?;
    assert_eq!(results.len(), 1);
    assert_eq!(results[0]["id"], global["id"]);
    Ok(())
}

#[test]
fn update_with_global_scope_promotes_a_project_memory() -> Result<(), TestError> {
    let (_dir, mut server) = server()?;
    let stored = body_of(&tool_call(
        &mut server,
        "memory_store",
        json!({"project_id": "repo-a", "content": "the user wants conventional commits"}),
    )?)?;
    let promoted = tool_call(
        &mut server,
        "memory_update",
        json!({"id": stored["id"], "scope": "global"}),
    )?;
    assert_eq!(promoted["result"]["isError"], false, "{promoted}");
    let promoted = body_of(&promoted)?;
    assert_eq!(promoted["id"], stored["id"]);
    assert_eq!(promoted["scope"], "global");

    let elsewhere = body_of(&tool_call(
        &mut server,
        "memory_search",
        json!({"project_id": "repo-b", "query": "conventional commits"}),
    )?)?;
    assert_eq!(elsewhere["results"][0]["id"], stored["id"]);

    // A global memory is not sent back to a project with memory_update.
    let back = tool_call(
        &mut server,
        "memory_update",
        json!({"id": stored["id"], "scope": "project"}),
    )?;
    assert_eq!(back["result"]["isError"], true);
    Ok(())
}

#[test]
fn an_unknown_scope_is_a_tool_error() -> Result<(), TestError> {
    let (_dir, mut server) = server()?;
    let response = tool_call(
        &mut server,
        "memory_store",
        json!({"project_id": "p", "content": "anything", "scope": "team"}),
    )?;
    assert_eq!(response["result"]["isError"], true);
    assert!(text_of(&response)?.contains("project o global"));
    Ok(())
}

#[test]
fn a_duplicate_of_a_global_memory_says_so() -> Result<(), TestError> {
    let (_dir, mut server) = server()?;
    let global = body_of(&tool_call(
        &mut server,
        "memory_store",
        json!({"content": "the user wants conventional commits", "scope": "global"}),
    )?)?;
    let again = body_of(&tool_call(
        &mut server,
        "memory_store",
        json!({"project_id": "repo-a", "content": "the user wants conventional commits"}),
    )?)?;
    assert_eq!(again["stored"], false);
    assert_eq!(again["duplicate_of"]["id"], global["id"]);
    assert_eq!(again["duplicate_of"]["scope"], "global");
    Ok(())
}

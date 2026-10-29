use memory_tool::{infrastructure::memory_api_client::MemoryApiClient, mcp::McpServer};
use serde_json::{json, Value};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    process::{Command, Stdio},
    thread,
};

type TestError = Box<dyn std::error::Error + Send + Sync>;

struct CapturedRequest {
    request_line: String,
    body: Value,
}

/// Serves exactly one HTTP request with the given status and JSON body and returns what it received.
fn mock_api(
    status: &'static str,
    response_body: Value,
) -> Result<
    (
        String,
        thread::JoinHandle<Result<CapturedRequest, TestError>>,
    ),
    TestError,
> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let address = listener.local_addr()?;
    let handle = thread::spawn(move || -> Result<CapturedRequest, TestError> {
        let (stream, _) = listener.accept()?;
        let mut reader = BufReader::new(stream);
        let mut request_line = String::new();
        reader.read_line(&mut request_line)?;
        let mut content_length = 0_usize;
        loop {
            let mut header = String::new();
            reader.read_line(&mut header)?;
            let header = header.trim_end();
            if header.is_empty() {
                break;
            }
            if let Some((name, value)) = header.split_once(':') {
                if name.eq_ignore_ascii_case("content-length") {
                    content_length = value.trim().parse()?;
                }
            }
        }
        let mut body = vec![0_u8; content_length];
        reader.read_exact(&mut body)?;
        let payload = response_body.to_string();
        let response = format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
            payload.len()
        );
        reader.get_mut().write_all(response.as_bytes())?;
        Ok(CapturedRequest {
            request_line: request_line.trim_end().to_string(),
            body: serde_json::from_slice(&body)?,
        })
    });
    Ok((format!("http://{address}"), handle))
}

fn join(
    handle: thread::JoinHandle<Result<CapturedRequest, TestError>>,
) -> Result<CapturedRequest, TestError> {
    handle.join().map_err(|_| "mock API thread panicked")?
}

fn offline_server() -> Result<McpServer, TestError> {
    // Port 9 (discard) is never used by these tests: requests that reach the API would fail loudly.
    Ok(McpServer::new(MemoryApiClient::new("http://127.0.0.1:9")?))
}

async fn call(server: &McpServer, message: Value) -> Result<Value, TestError> {
    let response = server
        .handle_message(&message.to_string())
        .await
        .ok_or("expected a response")?;
    Ok(serde_json::from_str(&response)?)
}

fn record(content: &str) -> Value {
    json!({
        "id": "6f1c1a52-6a59-4c2e-9d55-0c3c4f0b9a10",
        "project_id": "proyecto-A",
        "content": content,
        "embedding": vec![0.1_f32; 768],
        "metadata": {"source": "notes"}
    })
}

#[tokio::test]
async fn test_initialize_negotiates_version_and_advertises_tools() -> Result<(), TestError> {
    let server = offline_server()?;
    let response = call(
        &server,
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-03-26",
            "capabilities": {},
            "clientInfo": {"name": "test", "version": "0"}
        }}),
    )
    .await?;

    assert_eq!(response["jsonrpc"], "2.0");
    assert_eq!(response["id"], 1);
    assert_eq!(response["result"]["protocolVersion"], "2025-03-26");
    assert!(response["result"]["capabilities"]["tools"].is_object());
    assert_eq!(response["result"]["serverInfo"]["name"], "memory-tool");

    let unknown = call(
        &server,
        json!({"jsonrpc": "2.0", "id": 2, "method": "initialize", "params": {"protocolVersion": "1999-01-01"}}),
    )
    .await?;
    assert_eq!(unknown["result"]["protocolVersion"], "2025-06-18");
    Ok(())
}

#[tokio::test]
async fn test_tools_list_describes_store_and_search() -> Result<(), TestError> {
    let server = offline_server()?;
    let response = call(
        &server,
        json!({"jsonrpc": "2.0", "id": "a", "method": "tools/list"}),
    )
    .await?;

    assert_eq!(response["id"], "a");
    let tools = response["result"]["tools"]
        .as_array()
        .ok_or("tools must be an array")?;
    assert_eq!(tools.len(), 2);

    let store = &tools[0];
    assert_eq!(store["name"], "memory_store");
    assert_eq!(store["inputSchema"]["type"], "object");
    assert_eq!(
        store["inputSchema"]["required"],
        json!(["project_id", "content"])
    );

    let search = &tools[1];
    assert_eq!(search["name"], "memory_search");
    assert_eq!(
        search["inputSchema"]["required"],
        json!(["project_id", "query"])
    );
    assert_eq!(search["inputSchema"]["properties"]["limit"]["default"], 10);
    Ok(())
}

#[tokio::test]
async fn test_memory_store_forwards_to_api_and_omits_embedding() -> Result<(), TestError> {
    let (url, handle) = mock_api("201 Created", record("hello"))?;
    let server = McpServer::new(MemoryApiClient::new(&url)?);

    let response = call(
        &server,
        json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {
            "name": "memory_store",
            "arguments": {"project_id": "proyecto-A", "content": "hello", "metadata": {"source": "notes"}}
        }}),
    )
    .await?;

    let request = join(handle)?;
    assert_eq!(request.request_line, "POST /memory/store HTTP/1.1");
    assert_eq!(
        request.body,
        json!({"project_id": "proyecto-A", "content": "hello", "metadata": {"source": "notes"}})
    );

    assert_eq!(response["result"]["isError"], false);
    assert_eq!(response["result"]["content"][0]["type"], "text");
    let text = response["result"]["content"][0]["text"]
        .as_str()
        .ok_or("text expected")?;
    let stored: Value = serde_json::from_str(text)?;
    assert_eq!(stored["content"], "hello");
    assert_eq!(stored["project_id"], "proyecto-A");
    assert!(stored.get("embedding").is_none());
    Ok(())
}

#[tokio::test]
async fn test_memory_search_forwards_limit_and_filter() -> Result<(), TestError> {
    let (url, handle) = mock_api("200 OK", json!([record("first"), record("second")]))?;
    let server = McpServer::new(MemoryApiClient::new(&url)?);

    let response = call(
        &server,
        json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {
            "name": "memory_search",
            "arguments": {"project_id": "proyecto-A", "query": "hello", "limit": 2, "metadata": {"source": "notes"}}
        }}),
    )
    .await?;

    let request = join(handle)?;
    assert_eq!(request.request_line, "POST /memory/search HTTP/1.1");
    assert_eq!(
        request.body,
        json!({"project_id": "proyecto-A", "query": "hello", "limit": 2, "metadata": {"source": "notes"}})
    );

    assert_eq!(response["result"]["isError"], false);
    let text = response["result"]["content"][0]["text"]
        .as_str()
        .ok_or("text expected")?;
    let results: Value = serde_json::from_str(text)?;
    let results = results.as_array().ok_or("array expected")?;
    assert_eq!(results.len(), 2);
    assert_eq!(results[0]["content"], "first");
    assert!(results.iter().all(|item| item.get("embedding").is_none()));
    Ok(())
}

#[tokio::test]
async fn test_api_error_becomes_tool_error() -> Result<(), TestError> {
    let (url, handle) = mock_api(
        "400 Bad Request",
        json!({"error": "project_id must not be empty"}),
    )?;
    let server = McpServer::new(MemoryApiClient::new(&url)?);

    let response = call(
        &server,
        json!({"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": {
            "name": "memory_search",
            "arguments": {"project_id": " ", "query": "hello"}
        }}),
    )
    .await?;

    join(handle)?;
    assert_eq!(response["result"]["isError"], true);
    let text = response["result"]["content"][0]["text"]
        .as_str()
        .ok_or("text expected")?;
    assert!(text.contains("400"));
    assert!(text.contains("project_id must not be empty"));
    Ok(())
}

#[tokio::test]
async fn test_invalid_tool_calls_return_invalid_params() -> Result<(), TestError> {
    let server = offline_server()?;

    let unknown = call(
        &server,
        json!({"jsonrpc": "2.0", "id": 6, "method": "tools/call", "params": {"name": "memory_delete", "arguments": {}}}),
    )
    .await?;
    assert_eq!(unknown["error"]["code"], -32602);

    let missing = call(
        &server,
        json!({"jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": {"name": "memory_store", "arguments": {"project_id": "p"}}}),
    )
    .await?;
    assert_eq!(missing["id"], 7);
    assert_eq!(missing["error"]["code"], -32602);
    Ok(())
}

#[tokio::test]
async fn test_protocol_errors_and_notifications() -> Result<(), TestError> {
    let server = offline_server()?;

    let unknown = call(
        &server,
        json!({"jsonrpc": "2.0", "id": 8, "method": "resources/list"}),
    )
    .await?;
    assert_eq!(unknown["error"]["code"], -32601);

    let ping = call(
        &server,
        json!({"jsonrpc": "2.0", "id": 9, "method": "ping"}),
    )
    .await?;
    assert_eq!(ping["result"], json!({}));

    let notification = server
        .handle_message(
            &json!({"jsonrpc": "2.0", "method": "notifications/initialized"}).to_string(),
        )
        .await;
    assert!(notification.is_none());

    let parse = server
        .handle_message("{not json")
        .await
        .ok_or("expected a response")?;
    let parse: Value = serde_json::from_str(&parse)?;
    assert_eq!(parse["error"]["code"], -32700);
    assert!(parse["id"].is_null());

    let invalid = server
        .handle_message("[1, 2]")
        .await
        .ok_or("expected a response")?;
    let invalid: Value = serde_json::from_str(&invalid)?;
    assert_eq!(invalid["error"]["code"], -32600);
    Ok(())
}

#[test]
fn test_stdio_binary_answers_only_json_rpc() -> Result<(), TestError> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_memory_mcp"))
        .env("MEMORY_API_URL", "http://127.0.0.1:9")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;

    {
        let mut stdin = child.stdin.take().ok_or("stdin unavailable")?;
        let messages = [
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}}),
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
        ];
        for message in messages {
            writeln!(stdin, "{message}")?;
        }
        // Dropping stdin closes the stream so the server exits.
    }

    let output = child.wait_with_output()?;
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

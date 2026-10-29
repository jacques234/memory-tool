//! Minimal MCP server (stdio transport, tools only) that adapts the memory HTTP API for agents.

pub mod tools;

use crate::infrastructure::memory_api_client::MemoryApiClient;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

const SUPPORTED_PROTOCOL_VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];
const LATEST_PROTOCOL_VERSION: &str = SUPPORTED_PROTOCOL_VERSIONS[0];

const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;

pub struct McpServer {
    api: MemoryApiClient,
}

impl McpServer {
    pub fn new(api: MemoryApiClient) -> Self {
        Self { api }
    }

    /// Handles one JSON-RPC message and returns the serialized response, or `None`
    /// for notifications and other messages that must not be answered.
    pub async fn handle_message(&self, message: &str) -> Option<String> {
        let message: Value = match serde_json::from_str(message) {
            Ok(value) => value,
            Err(error) => {
                return Some(error_response(
                    Value::Null,
                    PARSE_ERROR,
                    &format!("parse error: {error}"),
                ))
            }
        };
        let Some(fields) = message.as_object() else {
            return Some(error_response(
                Value::Null,
                INVALID_REQUEST,
                "invalid request: expected a JSON object",
            ));
        };

        let method = fields.get("method").and_then(Value::as_str);
        let id = fields.get("id").cloned()?;
        let Some(method) = method else {
            if fields.contains_key("result") || fields.contains_key("error") {
                return None;
            }
            return Some(error_response(
                id,
                INVALID_REQUEST,
                "invalid request: missing method",
            ));
        };
        let params = fields.get("params").cloned().unwrap_or_else(|| json!({}));

        let outcome = match method {
            "initialize" => Ok(initialize(&params)),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({ "tools": tools::definitions() })),
            "tools/call" => self.call_tool(params).await,
            other => Err((METHOD_NOT_FOUND, format!("method not found: {other}"))),
        };

        Some(match outcome {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }).to_string(),
            Err((code, message)) => error_response(id, code, &message),
        })
    }

    async fn call_tool(&self, params: Value) -> Result<Value, (i64, String)> {
        let Some(name) = params.get("name").and_then(Value::as_str) else {
            return Err((
                INVALID_PARAMS,
                "tools/call requires a string `name`".to_string(),
            ));
        };
        let arguments = params
            .get("arguments")
            .cloned()
            .unwrap_or_else(|| json!({}));
        tools::call(&self.api, name, arguments)
            .await
            .map_err(|message| (INVALID_PARAMS, message))
    }
}

/// Reads newline-delimited JSON-RPC messages from stdin and writes responses to stdout
/// until stdin is closed. stdout carries nothing but protocol messages.
pub async fn run_stdio(server: McpServer) -> std::io::Result<()> {
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    let mut stdout = tokio::io::stdout();
    while let Some(line) = lines.next_line().await? {
        if line.trim().is_empty() {
            continue;
        }
        if let Some(response) = server.handle_message(&line).await {
            stdout.write_all(response.as_bytes()).await?;
            stdout.write_all(b"\n").await?;
            stdout.flush().await?;
        }
    }
    Ok(())
}

fn initialize(params: &Value) -> Value {
    let requested = params.get("protocolVersion").and_then(Value::as_str);
    let version = requested
        .filter(|version| SUPPORTED_PROTOCOL_VERSIONS.contains(version))
        .unwrap_or(LATEST_PROTOCOL_VERSION);
    json!({
        "protocolVersion": version,
        "capabilities": { "tools": {} },
        "serverInfo": { "name": "memory-tool", "version": env!("CARGO_PKG_VERSION") },
        "instructions": "Long-term vector memory. Use memory_search before answering questions about prior work in a project, and memory_store to save durable facts, decisions, and preferences. Always pass the same project_id for the same project."
    })
}

fn error_response(id: Value, code: i64, message: &str) -> String {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": code, "message": message }
    })
    .to_string()
}

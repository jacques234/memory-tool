//! Minimal MCP server (stdio transport, tools only) over the local memory service.

pub mod tools;

use crate::domain::error::MemoryError;
use crate::services::memory_service::MemoryService;
use serde_json::{json, Value};
use std::io::{BufRead, Write};
use std::path::PathBuf;

const SUPPORTED_PROTOCOL_VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];
const LATEST_PROTOCOL_VERSION: &str = SUPPORTED_PROTOCOL_VERSIONS[0];

const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;

pub struct McpServer {
    service: Result<MemoryService, MemoryError>,
    cwd: PathBuf,
    env_project: Option<String>,
}

impl McpServer {
    /// A failed service does not stop the server: protocol calls still work and every
    /// tool call reports the error to the agent.
    pub fn new(
        service: Result<MemoryService, MemoryError>,
        cwd: PathBuf,
        env_project: Option<String>,
    ) -> Self {
        Self {
            service,
            cwd,
            env_project,
        }
    }

    /// Handles one JSON-RPC message and returns the serialized response, or `None`
    /// for notifications and other messages that must not be answered.
    pub fn handle_message(&mut self, message: &str) -> Option<String> {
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
            "tools/call" => self.call_tool(&params),
            other => Err((METHOD_NOT_FOUND, format!("method not found: {other}"))),
        };

        Some(match outcome {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }).to_string(),
            Err((code, message)) => error_response(id, code, &message),
        })
    }

    fn call_tool(&mut self, params: &Value) -> Result<Value, (i64, String)> {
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
        let context = tools::Context {
            cwd: &self.cwd,
            env_project: self.env_project.as_deref(),
        };
        tools::call(&mut self.service, &context, name, arguments)
            .map_err(|message| (INVALID_PARAMS, message))
    }
}

/// Reads newline-delimited JSON-RPC messages from `input` and writes responses to `output`
/// until `input` is closed. `output` carries nothing but protocol messages.
/// A line that is not valid UTF-8 gets a parse error; the server keeps running.
pub fn run_stdio(
    mut server: McpServer,
    mut input: impl BufRead,
    mut output: impl Write,
) -> std::io::Result<()> {
    let mut buffer = Vec::new();
    loop {
        buffer.clear();
        if input.read_until(b'\n', &mut buffer)? == 0 {
            return Ok(());
        }
        let line = String::from_utf8_lossy(&buffer);
        if line.trim().is_empty() {
            continue;
        }
        let response = if std::str::from_utf8(&buffer).is_err() {
            Some(error_response(
                Value::Null,
                PARSE_ERROR,
                "parse error: the message is not valid UTF-8",
            ))
        } else {
            server.handle_message(line.trim_end_matches(['\n', '\r']))
        };
        if let Some(response) = response {
            output.write_all(response.as_bytes())?;
            output.write_all(b"\n")?;
            output.flush()?;
        }
    }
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
        "instructions": "Long-term local memory. Use memory_search before answering questions about prior work in a project and memory_store to save durable facts, decisions and preferences. Always pass project_id with the repository name; it is only inferred from the git repository as a fallback."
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

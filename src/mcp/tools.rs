use crate::infrastructure::memory_api_client::{ApiError, MemoryApiClient};
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Deserialize)]
struct StoreArguments {
    project_id: String,
    content: String,
    metadata: Option<Value>,
}

#[derive(Deserialize)]
struct SearchArguments {
    project_id: String,
    query: String,
    limit: Option<i64>,
    metadata: Option<Value>,
}

/// Tool definitions returned by `tools/list`.
pub fn definitions() -> Value {
    json!([
        {
            "name": "memory_store",
            "title": "Store memory",
            "description": "Store a piece of long-term memory for a project. The text is embedded locally and saved so it can be recalled later with memory_search.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_id": {
                        "type": "string",
                        "minLength": 1,
                        "description": "Namespace that isolates memories, e.g. a repository or project name."
                    },
                    "content": {
                        "type": "string",
                        "minLength": 1,
                        "description": "Text to remember."
                    },
                    "metadata": {
                        "type": "object",
                        "description": "Optional JSON object stored with the memory, usable later as a search filter."
                    }
                },
                "required": ["project_id", "content"]
            }
        },
        {
            "name": "memory_search",
            "title": "Search memory",
            "description": "Semantic search over a project's stored memories. Returns the most similar memories first.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_id": {
                        "type": "string",
                        "minLength": 1,
                        "description": "Namespace to search; memories from other projects are never returned."
                    },
                    "query": {
                        "type": "string",
                        "minLength": 1,
                        "description": "Natural-language text to search for."
                    },
                    "limit": {
                        "type": "integer",
                        "minimum": 1,
                        "default": 10,
                        "description": "Maximum number of memories to return."
                    },
                    "metadata": {
                        "type": "object",
                        "description": "Optional JSON object; only memories whose metadata contains it are returned."
                    }
                },
                "required": ["project_id", "query"]
            }
        }
    ])
}

/// Executes a tool. `Err` means invalid params (unknown tool or bad arguments);
/// API failures are reported inside the result with `isError: true`.
pub async fn call(api: &MemoryApiClient, name: &str, arguments: Value) -> Result<Value, String> {
    match name {
        "memory_store" => {
            let args: StoreArguments = parse_arguments(name, arguments)?;
            let outcome = api
                .store(&args.project_id, &args.content, args.metadata.as_ref())
                .await;
            Ok(tool_result(outcome))
        }
        "memory_search" => {
            let args: SearchArguments = parse_arguments(name, arguments)?;
            let outcome = api
                .search(
                    &args.project_id,
                    &args.query,
                    args.limit,
                    args.metadata.as_ref(),
                )
                .await;
            Ok(tool_result(outcome))
        }
        other => Err(format!("unknown tool: {other}")),
    }
}

fn parse_arguments<T: for<'de> Deserialize<'de>>(
    name: &str,
    arguments: Value,
) -> Result<T, String> {
    serde_json::from_value(arguments)
        .map_err(|error| format!("invalid arguments for {name}: {error}"))
}

fn tool_result(outcome: Result<Value, ApiError>) -> Value {
    match outcome {
        Ok(value) => text_content(without_embeddings(value).to_string(), false),
        Err(error) => text_content(error.to_string(), true),
    }
}

fn text_content(text: String, is_error: bool) -> Value {
    json!({
        "content": [{"type": "text", "text": text}],
        "isError": is_error
    })
}

/// Embeddings are 768 floats per record; they are useless to an agent and waste its context.
fn without_embeddings(value: Value) -> Value {
    match value {
        Value::Array(items) => Value::Array(items.into_iter().map(without_embeddings).collect()),
        Value::Object(mut fields) => {
            fields.remove("embedding");
            Value::Object(fields)
        }
        other => other,
    }
}

use crate::domain::error::MemoryError;
use crate::domain::models::Kind;
use crate::services::memory_service::{MemoryService, NewMemory, SearchFilter, StoreOutcome};
use crate::services::project::resolve_project;
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::Path;

const DEFAULT_LIMIT: usize = 10;

const PROJECT_ID_DESCRIPTION: &str = "Repository or project name. Always pass it; if omitted it is inferred from the git repository the server runs in, and the call fails if that is not possible.";

pub struct Context<'a> {
    pub cwd: &'a Path,
    pub env_project: Option<&'a str>,
}

#[derive(Deserialize)]
struct StoreArguments {
    project_id: Option<String>,
    content: String,
    metadata: Option<Value>,
}

#[derive(Deserialize)]
struct SearchArguments {
    project_id: Option<String>,
    query: String,
    limit: Option<i64>,
    metadata: Option<Value>,
}

#[derive(Deserialize)]
struct DeleteArguments {
    id: String,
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
                        "description": PROJECT_ID_DESCRIPTION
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
                "required": ["content"]
            }
        },
        {
            "name": "memory_search",
            "title": "Search memory",
            "description": "Semantic and keyword search over a project's stored memories. Returns the most relevant memories first.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_id": {
                        "type": "string",
                        "minLength": 1,
                        "description": PROJECT_ID_DESCRIPTION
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
                "required": ["query"]
            }
        },
        {
            "name": "memory_delete",
            "title": "Delete memory",
            "description": "Delete a stored memory by its id.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": {
                        "type": "string",
                        "minLength": 1,
                        "description": "Id of the memory to delete."
                    }
                },
                "required": ["id"]
            }
        }
    ])
}

/// Executes a tool. `Err` means invalid params (unknown tool or bad arguments);
/// service failures are reported inside the result with `isError: true`.
pub fn call(
    service: &mut Result<MemoryService, MemoryError>,
    context: &Context<'_>,
    name: &str,
    arguments: Value,
) -> Result<Value, String> {
    let outcome = match name {
        "memory_store" => {
            let args: StoreArguments = parse_arguments(name, arguments)?;
            run(service, |service| {
                let project = project_of(context, args.project_id.as_deref())?;
                let outcome = service.store(NewMemory {
                    project_id: &project,
                    content: &args.content,
                    kind: Kind::Project,
                    metadata: args.metadata,
                    force: false,
                })?;
                match outcome {
                    StoreOutcome::Stored(memory) => to_json(&memory),
                    StoreOutcome::Duplicate(duplicate) => Ok(json!({
                        "stored": false,
                        "duplicate_of": {
                            "id": duplicate.memory.id,
                            "similarity": duplicate.similarity,
                        },
                    })),
                }
            })
        }
        "memory_search" => {
            let args: SearchArguments = parse_arguments(name, arguments)?;
            run(service, |service| {
                let project = project_of(context, args.project_id.as_deref())?;
                let limit = match args.limit {
                    None => DEFAULT_LIMIT,
                    Some(limit) => usize::try_from(limit)
                        .ok()
                        .filter(|limit| *limit >= 1)
                        .ok_or_else(|| {
                            MemoryError::InvalidInput("limit must be at least 1".into())
                        })?,
                };
                let filter = SearchFilter {
                    metadata: args.metadata,
                    kind: None,
                };
                let hits = service.search(&project, &args.query, limit, &filter)?;
                Ok(json!({ "project_id": project, "results": to_json(&hits)? }))
            })
        }
        "memory_delete" => {
            let args: DeleteArguments = parse_arguments(name, arguments)?;
            run(service, |service| {
                Ok(json!({ "deleted": service.delete(&args.id)? }))
            })
        }
        other => return Err(format!("unknown tool: {other}")),
    };
    Ok(match outcome {
        Ok(value) => text_content(value.to_string(), false),
        Err(error) => text_content(error.to_string(), true),
    })
}

fn run(
    service: &mut Result<MemoryService, MemoryError>,
    action: impl FnOnce(&mut MemoryService) -> Result<Value, MemoryError>,
) -> Result<Value, MemoryError> {
    match service {
        Ok(service) => action(service),
        Err(error) => Err(error.clone()),
    }
}

fn project_of(context: &Context<'_>, explicit: Option<&str>) -> Result<String, MemoryError> {
    resolve_project(explicit, context.env_project, context.cwd)
}

fn to_json<T: serde::Serialize>(value: &T) -> Result<Value, MemoryError> {
    serde_json::to_value(value).map_err(|error| MemoryError::Storage(error.to_string()))
}

fn parse_arguments<T: for<'de> Deserialize<'de>>(
    name: &str,
    arguments: Value,
) -> Result<T, String> {
    serde_json::from_value(arguments)
        .map_err(|error| format!("invalid arguments for {name}: {error}"))
}

fn text_content(text: String, is_error: bool) -> Value {
    json!({
        "content": [{"type": "text", "text": text}],
        "isError": is_error
    })
}

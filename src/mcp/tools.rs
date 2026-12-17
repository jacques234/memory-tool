use crate::domain::error::MemoryError;
use crate::domain::models::Kind;
use crate::services::memory_service::{
    MemoryChanges, MemoryService, NewMemory, SearchFilter, StoreOutcome,
};
use crate::services::project::resolve_project;
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::Path;

const DEFAULT_LIMIT: usize = 10;
const DUPLICATE_PREVIEW_CHARS: usize = 300;
const DUPLICATE_HINT: &str = "Ya existe una memoria muy parecida. Si el hecho cambió, usa memory_update con ese id; si es distinta, vuelve a llamar con force: true.";

const STORE_DESCRIPTION: &str = "Store a piece of long-term memory for a project. The text is embedded locally and saved so it can be recalled later with memory_search. Choose a kind (default project):\n- project: General project facts (structure, delivery status).\n- decision: Design or architecture decisions and their reason.\n- gotcha: Traps: odd errors, order that matters, missing variables.\n- command: Commands to build, test or run.\n- preference: The user's preferences for this project.\nIf the result has stored: false, a very similar memory already exists: call memory_update with the returned duplicate_of.id if the fact changed, or call memory_store again with force: true if it is a different memory.";

const PROJECT_ID_DESCRIPTION: &str = "Repository or project name. Always pass it; if omitted it is inferred from the git repository the server runs in, and the call fails if that is not possible.";

pub struct Context<'a> {
    pub cwd: &'a Path,
    pub env_project: Option<&'a str>,
}

#[derive(Deserialize)]
struct StoreArguments {
    project_id: Option<String>,
    content: String,
    kind: Option<String>,
    force: Option<bool>,
    metadata: Option<Value>,
}

#[derive(Deserialize)]
struct SearchArguments {
    project_id: Option<String>,
    query: String,
    limit: Option<i64>,
    kind: Option<String>,
    metadata: Option<Value>,
}

#[derive(Deserialize)]
struct DeleteArguments {
    id: String,
}

#[derive(Deserialize)]
struct UpdateArguments {
    id: String,
    content: Option<String>,
    kind: Option<String>,
    metadata: Option<Value>,
}

/// Tool definitions returned by `tools/list`.
pub fn definitions() -> Value {
    json!([
        {
            "name": "memory_store",
            "title": "Store memory",
            "description": STORE_DESCRIPTION,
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
                    },
                    "kind": kind_schema("Kind of memory; defaults to project."),
                    "force": {
                        "type": "boolean",
                        "default": false,
                        "description": "Store even if a very similar memory already exists."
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
                    },
                    "kind": kind_schema("Optional; only memories of this kind are returned.")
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
        },
        {
            "name": "memory_update",
            "title": "Update memory",
            "description": "Update an existing memory by id. Use it when a fact changed instead of deleting and storing again.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": {
                        "type": "string",
                        "minLength": 1,
                        "description": "Id of the memory to update."
                    },
                    "content": {
                        "type": "string",
                        "minLength": 1,
                        "description": "New text for the memory."
                    },
                    "kind": kind_schema("New kind for the memory."),
                    "metadata": {
                        "type": "object",
                        "description": "New JSON object replacing the memory metadata."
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
                let kind = parse_kind(args.kind.as_deref())?.unwrap_or(Kind::Project);
                let outcome = service.store(NewMemory {
                    project_id: &project,
                    content: &args.content,
                    kind,
                    metadata: args.metadata,
                    force: args.force.unwrap_or(false),
                })?;
                match outcome {
                    StoreOutcome::Stored(memory) => {
                        let mut body = to_json(&memory)?;
                        body["stored"] = json!(true);
                        Ok(body)
                    }
                    StoreOutcome::Duplicate(duplicate) => Ok(json!({
                        "stored": false,
                        "duplicate_of": {
                            "id": duplicate.memory.id,
                            "kind": duplicate.memory.kind,
                            "content": duplicate.memory.content.chars().take(DUPLICATE_PREVIEW_CHARS).collect::<String>(),
                            "similarity": duplicate.similarity,
                        },
                        "hint": DUPLICATE_HINT,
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
                    kind: parse_kind(args.kind.as_deref())?,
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
        "memory_update" => {
            let args: UpdateArguments = parse_arguments(name, arguments)?;
            run(service, |service| {
                let kind = parse_kind(args.kind.as_deref())?;
                let memory = service.update(
                    &args.id,
                    MemoryChanges {
                        content: args.content,
                        kind,
                        metadata: args.metadata,
                    },
                )?;
                to_json(&memory)
            })
        }
        other => return Err(format!("unknown tool: {other}")),
    };
    Ok(match outcome {
        Ok(value) => text_content(value.to_string(), false),
        Err(error) => text_content(error.to_string(), true),
    })
}

fn kind_schema(description: &str) -> Value {
    json!({
        "type": "string",
        "enum": Kind::ALL.iter().map(|kind| kind.as_str()).collect::<Vec<_>>(),
        "description": description
    })
}

fn parse_kind(kind: Option<&str>) -> Result<Option<Kind>, MemoryError> {
    kind.map(Kind::parse).transpose()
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

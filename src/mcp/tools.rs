use crate::domain::error::MemoryError;
use crate::domain::models::{Kind, Scope, GLOBAL_PROJECT};
use crate::services::memory_service::{
    MemoryChanges, MemoryService, NewMemory, SearchFilter, StoreOutcome,
};
use crate::services::project::{label_scope, resolve_project};
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::Path;

const DEFAULT_LIMIT: usize = 10;
const DUPLICATE_PREVIEW_CHARS: usize = 300;
const DUPLICATE_HINT: &str = "Ya existe una memoria muy parecida. Si el hecho cambió, vuelve a guardar con supersedes y ese id para reemplazarla; si solo corriges el texto, usa memory_update; si es distinta, vuelve a llamar con force: true.";

const STORE_DESCRIPTION: &str = "Store a piece of long-term memory for a project. The text is embedded locally and saved so it can be recalled later with memory_search. Choose a kind (default project):\n- project: General project facts (structure, delivery status).\n- decision: Design or architecture decisions and their reason.\n- gotcha: Traps: odd errors, order that matters, missing variables.\n- command: Commands to build, test or run.\n- preference: The user's preferences for this project.\nA memory belongs to one project. Pass scope: \"global\" only for what holds in every repository (the user's own preferences and conventions, facts about their machine): global memories are returned by memory_search in every project.\nWhen a fact changed, store the new one with supersedes set to the id of the old memory: the old one is kept as history and stops showing up. If the result has stored: false, a very similar memory already exists: store again with supersedes set to the returned duplicate_of.id if the fact changed, call memory_update with that id if you are only fixing its text, or store again with force: true if it is a different memory.";

const ID_DESCRIPTION_SUFFIX: &str = " Its first 8 characters are enough.";

const SCOPE_STORE_DESCRIPTION: &str = "project (default) stores the memory for this project only. global stores it for every project, and project_id is ignored: use it only for what holds in any repository.";

const SCOPE_SEARCH_DESCRIPTION: &str = "project (default) searches this project's memories together with the global ones. global searches only the global ones, and project_id is ignored.";

const SCOPE_UPDATE_DESCRIPTION: &str = "Pass global to move a project memory out of its project so that it applies to every project. A global memory cannot be moved back.";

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
    supersedes: Option<String>,
    rejected: Option<bool>,
    scope: Option<String>,
}

#[derive(Deserialize)]
struct SearchArguments {
    project_id: Option<String>,
    query: String,
    limit: Option<i64>,
    kind: Option<String>,
    metadata: Option<Value>,
    include_superseded: Option<bool>,
    scope: Option<String>,
}

#[derive(Deserialize)]
struct DeleteArguments {
    id: String,
    permanent: Option<bool>,
}

#[derive(Deserialize)]
struct UpdateArguments {
    id: String,
    content: Option<String>,
    kind: Option<String>,
    metadata: Option<Value>,
    rejected: Option<bool>,
    restore: Option<bool>,
    scope: Option<String>,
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
                    },
                    "supersedes": {
                        "type": "string",
                        "minLength": 1,
                        "description": format!("Id of the active memory of this project that this one replaces because the fact changed. The old memory is kept as history and no longer returned by default.{ID_DESCRIPTION_SUFFIX}")
                    },
                    "rejected": {
                        "type": "boolean",
                        "default": false,
                        "description": "Set to true when the memory records an alternative that was considered and turned down (what not to do). Search returns such memories labelled and after the accepted ones."
                    },
                    "scope": scope_schema(&Scope::ALL, SCOPE_STORE_DESCRIPTION)
                },
                "required": ["content"]
            }
        },
        {
            "name": "memory_search",
            "title": "Search memory",
            "description": "Semantic and keyword search over a project's stored memories and the global ones, which apply to every project and come labelled scope: global. Returns the most relevant memories first. Only active memories are searched; results with rejected: true are alternatives that were turned down.",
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
                    "kind": kind_schema("Optional; only memories of this kind are returned."),
                    "include_superseded": {
                        "type": "boolean",
                        "default": false,
                        "description": "Also return memories that were replaced by a newer one (status: superseded, with superseded_by). Use it to see how a fact changed over time."
                    },
                    "scope": scope_schema(&Scope::ALL, SCOPE_SEARCH_DESCRIPTION)
                },
                "required": ["query"]
            }
        },
        {
            "name": "memory_delete",
            "title": "Delete memory",
            "description": "Send a memory to the trash by its id. It stops showing up, can be brought back with memory_update restore: true, and is erased after 30 days. To replace a fact that changed, use memory_store with supersedes instead.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": {
                        "type": "string",
                        "minLength": 1,
                        "description": format!("Id of the memory to delete.{ID_DESCRIPTION_SUFFIX}")
                    },
                    "permanent": {
                        "type": "boolean",
                        "default": false,
                        "description": "Erase it now instead of sending it to the trash. Only for something that should never have been stored, such as a secret."
                    }
                },
                "required": ["id"]
            }
        },
        {
            "name": "memory_update",
            "title": "Update memory",
            "description": "Edit an existing memory by id: fix its text, kind or metadata, flag it as rejected, restore it, or make it global. When the fact itself changed, use memory_store with supersedes so the old version is kept as history.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": {
                        "type": "string",
                        "minLength": 1,
                        "description": format!("Id of the memory to update.{ID_DESCRIPTION_SUFFIX}")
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
                    },
                    "rejected": {
                        "type": "boolean",
                        "description": "Whether the memory records an alternative that was turned down."
                    },
                    "restore": {
                        "type": "boolean",
                        "default": false,
                        "description": "Bring the memory back from the trash, or make a superseded memory active again."
                    },
                    "scope": scope_schema(&[Scope::Global], SCOPE_UPDATE_DESCRIPTION)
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
                let project =
                    project_of(context, args.project_id.as_deref(), args.scope.as_deref())?;
                let kind = parse_kind(args.kind.as_deref())?.unwrap_or(Kind::Project);
                let outcome = service.store(NewMemory {
                    project_id: &project,
                    content: &args.content,
                    kind,
                    metadata: args.metadata,
                    force: args.force.unwrap_or(false),
                    supersedes: args.supersedes.as_deref(),
                    rejected: args.rejected.unwrap_or(false),
                })?;
                match outcome {
                    StoreOutcome::Stored(memory) => {
                        let mut body = to_json(&memory)?;
                        body["stored"] = json!(true);
                        if let Some(old) = args.supersedes.as_deref() {
                            body["supersedes"] = json!(service.get(old)?.id);
                        }
                        Ok(body)
                    }
                    StoreOutcome::Duplicate(duplicate) => Ok(labelled(json!({
                        "stored": false,
                        "duplicate_of": {
                            "id": duplicate.memory.id,
                            "project_id": duplicate.memory.project_id,
                            "kind": duplicate.memory.kind,
                            "content": duplicate.memory.content.chars().take(DUPLICATE_PREVIEW_CHARS).collect::<String>(),
                            "similarity": duplicate.similarity,
                        },
                        "hint": DUPLICATE_HINT,
                    }))),
                }
            })
        }
        "memory_search" => {
            let args: SearchArguments = parse_arguments(name, arguments)?;
            run(service, |service| {
                let project =
                    project_of(context, args.project_id.as_deref(), args.scope.as_deref())?;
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
                    include_superseded: args.include_superseded.unwrap_or(false),
                };
                let hits = service.search(&project, &args.query, limit, &filter)?;
                Ok(json!({ "project_id": project, "results": to_json(&hits)? }))
            })
        }
        "memory_delete" => {
            let args: DeleteArguments = parse_arguments(name, arguments)?;
            run(service, |service| {
                let deleted = if args.permanent.unwrap_or(false) {
                    service.purge(&args.id)?
                } else {
                    service.delete(&args.id)?
                };
                Ok(json!({ "deleted": deleted }))
            })
        }
        "memory_update" => {
            let args: UpdateArguments = parse_arguments(name, arguments)?;
            run(service, |service| {
                let kind = parse_kind(args.kind.as_deref())?;
                let make_global = match args.scope.as_deref().map(Scope::parse).transpose()? {
                    Some(Scope::Global) => true,
                    Some(Scope::Project) => {
                        return Err(MemoryError::InvalidInput(
                            "memory_update solo acepta scope global: una memoria global no \
                             vuelve a un proyecto; bórrala y guárdala en el proyecto"
                                .into(),
                        ))
                    }
                    None => false,
                };
                let memory = service.update(
                    &args.id,
                    MemoryChanges {
                        content: args.content,
                        kind,
                        metadata: args.metadata,
                        rejected: args.rejected,
                        restore: args.restore.unwrap_or(false),
                        make_global,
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

fn scope_schema(allowed: &[Scope], description: &str) -> Value {
    json!({
        "type": "string",
        "enum": allowed.iter().map(|scope| scope.as_str()).collect::<Vec<_>>(),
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

/// The project a call works on: the global one with `scope: "global"`,
/// otherwise the one given or inferred.
fn project_of(
    context: &Context<'_>,
    explicit: Option<&str>,
    scope: Option<&str>,
) -> Result<String, MemoryError> {
    match scope.map(Scope::parse).transpose()?.unwrap_or_default() {
        Scope::Global => Ok(GLOBAL_PROJECT.to_string()),
        Scope::Project => resolve_project(explicit, context.env_project, context.cwd),
    }
}

/// Memories as JSON, the global ones labelled `scope: "global"`.
fn to_json<T: serde::Serialize>(value: &T) -> Result<Value, MemoryError> {
    serde_json::to_value(value)
        .map(labelled)
        .map_err(|error| MemoryError::Storage(error.to_string()))
}

fn labelled(mut value: Value) -> Value {
    label_scope(&mut value);
    value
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

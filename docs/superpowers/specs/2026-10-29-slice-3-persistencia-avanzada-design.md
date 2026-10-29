# Slice 3: Project Namespaces and Metadata Filters

## Intent

Isolate vector memories by project and allow optional exact metadata filtering without changing the base persistence technology or test database.

## Goals

- Require `project_id` in `store_memory` and `search_similar`.
- Filter every similarity search with `WHERE project_id = $1` before vector ordering.
- Accept an optional JSONB containment filter using `@>` for one or multiple exact key-value pairs.
- Prove that a closer record from another project is never returned.
- Prove that metadata filtering selects only matching records and that `None` preserves unfiltered metadata behavior.

## Non-goals

- No partial, array-specific, numeric-range, or free-text metadata operators.
- No new database migration or changes to the development database.
- No services, Axum routes, MCP, or additional dependencies.
- No changes to the public Ollama client.

## Constraints

- Use the existing `memory_test` database and async lock for every destructive test.
- Follow one RED→GREEN cycle for project filtering and another for metadata filtering.
- Preserve existing behavior by updating prior tests with `project_id = "default"` and no metadata filter.
- Do not use `.unwrap()` in production code.

## Approaches

1. **JSONB containment (selected):** `Option<&Value>` bound to `@>` supports one or several exact key-value conditions with the existing index and no dynamic SQL construction.
2. **Single key-value filter:** simpler input, but cannot express combined metadata requirements. Rejected as unnecessarily limiting.

## Interfaces

```rust
store_memory(
    pool: &PgPool,
    project_id: &str,
    content: &str,
    embedding: &[f32],
    metadata: &Value,
) -> Result<MemoryRecord, Error>
```

```rust
search_similar(
    pool: &PgPool,
    project_id: &str,
    embedding: &[f32],
    limit: i64,
    metadata_filter: Option<&Value>,
) -> Result<Vec<MemoryRecord>, Error>
```

The query binds project, vector, limit, and optional filter in that order. Its predicate is `project_id = $1 AND ($4::jsonb IS NULL OR metadata @> $4)`, followed by `ORDER BY embedding <=> $2 LIMIT $3`.

## Verification

- `test_search_filters_by_project_id` stores a closer vector for `proyecto-B`, searches `proyecto-A`, and proves only A's record is returned.
- `test_search_filters_by_metadata` proves JSONB containment; existing searches with `None` prove optional behavior.
- Run all tests, `cargo check`, formatting, Compose validation, and development-data isolation checks.

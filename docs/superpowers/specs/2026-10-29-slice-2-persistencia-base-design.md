# Slice 2: Base Persistence Layer

## Intent

Persist and retrieve raw vector memories in PostgreSQL through sqlx, using real database tests isolated from development data.

## Goals

- Add sqlx with PostgreSQL, UUID, JSON, macros, and Tokio runtime support.
- Add the `pgvector` crate for `vector(768)` type mapping.
- Define the base `MemoryRecord` domain model.
- Implement `store_memory(pool, content, embedding, metadata) -> Result<MemoryRecord, Error>`.
- Implement `search_similar(pool, embedding, limit) -> Result<Vec<MemoryRecord>, Error>` using cosine distance `<=>` and nearest-first ordering.
- Test both operations against a real `memory_test` database created from the existing migration.

## Non-goals

- No project filtering, caller-supplied `project_id`, or metadata filtering.
- No Axum, services, MCP, or API routes.
- No changes to the development database or its stored records.
- No additional migration in this slice.

## Constraints

- Preserve strict TDD with one failing test per operation before implementation.
- Keep domain types independent from infrastructure.
- Do not use `.unwrap()` in production code.
- Tests must use `memory_test`, never the development `memory` database.
- Use `project_id = "default"` internally until Slice 3 changes the public signature.

## Approaches

1. **Dedicated test database (selected):** create `memory_test`, run the existing migration, and serialize destructive test setup through an async mutex. This isolates all cleanup from development data.
2. **Development database:** run tests against `memory` and truncate records. Rejected because it can delete local data and creates cross-test interference.

## Interfaces

`MemoryRecord` contains `id: Uuid`, `project_id: String`, `content: String`, `embedding: Vec<f32>`, and `metadata: serde_json::Value`.

`store_memory` inserts `project_id = "default"`, returns the persisted record, and accepts 768-dimensional embeddings.

`search_similar` orders by `embedding <=> $1` and applies the caller's limit. It does not filter projects.

## Verification

- `test_store_memory_persists_record` fails before `store_memory` exists, then proves a record can be read back.
- `test_search_similar_returns_nearest_first` fails before `search_similar` exists, then proves cosine ordering and the result limit.
- Run the full `cargo test` suite, `cargo check`, and Slice 0 Compose validation.
- Confirm development data was not used or modified by the tests.

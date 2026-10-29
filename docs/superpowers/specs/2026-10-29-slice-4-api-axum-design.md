# Slice 4: Orchestration and Axum API

## Intent

Expose memory storage and similarity search through HTTP while preserving the existing layered architecture and making Ollama replaceable by a deterministic mock in tests.

## Goals

- Add Axum and a runnable `src/main.rs` with shared `AppState`.
- Share a SQLx `PgPool` and a reusable `OllamaClient` through application state.
- Implement `MemoryService` to orchestrate embedding generation and persistence.
- Implement `POST /memory/store` and `POST /memory/search` with JSON validation.
- Return complete `MemoryRecord` values, including embeddings.
- Test store, search, and empty-project validation with mock Ollama and real isolated PostgreSQL.
- Run the API in `memory_api` on loopback port `3000`.

## Non-goals

- No authentication, authorization, MCP, OpenAPI, or production deployment.
- No additional metadata operators, pagination, or project-management endpoints.
- No client-supplied embeddings or alternate response shapes.
- No changes to development data or prior persistence behavior.

## Constraints

- Routes handle only HTTP; services orchestrate; infrastructure adapts PostgreSQL and Ollama; domain remains independent.
- Preserve the existing free `generate_embedding` function and its tests while adding a shared client.
- HTTP tests use mock Ollama and `memory_http_test`, never `memory` or `memory_test`.
- Do not use `.unwrap()` in production code.
- Keep direct dependencies limited to Axum plus required features of existing crates.

## Approaches

1. **Complete records and layered orchestration (selected):** return full `MemoryRecord` JSON and keep all orchestration in `MemoryService`. This makes inputs, outputs, and side effects explicit and testable.
2. **Responses without embeddings:** smaller payloads, but loses the selected transparent record contract and requires response-specific DTOs. Rejected by the user's choice.

## HTTP Contract

`POST /memory/store` accepts:

```json
{"project_id":"proyecto-A","content":"hello","metadata":{"source":"notes"}}
```

It generates an embedding, stores the record, and returns `201` with the complete record.

`POST /memory/search` accepts:

```json
{"project_id":"proyecto-A","query":"hello","limit":10,"metadata":{"source":"notes"}}
```

`limit` defaults to 10 and `metadata` defaults to no filter. It returns `200` with a list of complete records ordered by similarity.

Empty or whitespace-only `project_id` returns `400`. Empty content/query also returns `400`. Ollama failures map to `502`; persistence failures map to `500`. Malformed JSON and missing required fields use Axum's JSON rejection status.

## Verification

- Store HTTP test proves status, full response, generated embedding, and persisted data.
- Search HTTP test proves project isolation and JSONB filtering through the public endpoint.
- Empty-project test proves `400` without calling Ollama or writing to the database.
- Run all Rust tests, `cargo check`, formatting, Compose validation, and development-data isolation checks.
- Smoke-test the running API with a real Ollama search that writes no records.

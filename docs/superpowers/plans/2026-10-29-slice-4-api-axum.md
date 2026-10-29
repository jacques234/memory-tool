# Slice 4 Axum API Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Expose memory storage and search through a layered Axum API using shared PostgreSQL and Ollama clients.

**Architecture:** `AppState` and `router` are library interfaces used by `main.rs` and tests. Routes translate HTTP; `MemoryService` validates and orchestrates; infrastructure performs Ollama and PostgreSQL operations. HTTP tests use a real Axum listener, mock Ollama, and `memory_http_test`.

**Tech Stack:** Rust 2021, Axum, Tokio, Reqwest, sqlx, PostgreSQL, Serde JSON.

**Spec:** `docs/superpowers/specs/2026-10-29-slice-4-api-axum-design.md`

## Global Constraints

- Preserve the existing free `generate_embedding` API while adding shared `OllamaClient`.
- Routes contain no business orchestration; domain remains infrastructure-independent.
- Use `memory_http_test` for HTTP tests and never mutate `memory` or `memory_test`.
- Watch each new HTTP behavior fail before implementation.
- Add only Axum as a new direct crate; enable required features on existing crates.
- Do not use `.unwrap()` in production code or commit without explicit authorization.

## Review Focus

- Shared state: every request must use the same pool and reusable Ollama HTTP client.
- HTTP contract: statuses, JSON fields, full records, and default limit must match the spec.
- Validation side effects: empty project IDs must fail before Ollama or database writes.
- Test isolation: HTTP tests use mock Ollama and a database separate from all other suites.

---

### Task 1: Store Endpoint and Application Scaffold

**Files:**
- Modify: `Cargo.toml`
- Modify: `docker-compose.yml`
- Modify: `.env.example`
- Modify: `src/infrastructure/ollama_client.rs`
- Modify: `src/infrastructure/database.rs` only if reuse requires it
- Modify: `src/domain/models.rs`
- Modify: `src/lib.rs`
- Create: `src/main.rs`
- Create: `src/routes/mod.rs`
- Create: `src/routes/memory.rs`
- Create: `src/services/mod.rs`
- Create: `src/services/memory_service.rs`
- Create: `tests/http_memory.rs`

**Interfaces:**
- Consumes: existing Ollama and persistence infrastructure.
- Produces: `OllamaClient`, `AppState::new`, `router`, `MemoryService`, and `POST /memory/store`.

- [ ] **Step 1: Configure the API and isolated HTTP database**

Add Axum `0.8`, Tokio `net`, and UUID's `serde` feature. Add `TEST_HTTP_DATABASE_URL=postgresql://memory:memory@postgres:5432/memory_http_test` and loopback API port `3000`. Create `memory_http_test` only if absent and record the development-table count.

- [ ] **Step 2: Write the failing store HTTP test and helpers**

In `tests/http_memory.rs`, create an async HTTP DB lock, migration helper using only `TEST_HTTP_DATABASE_URL`, mock Ollama returning 768 values, and a real Axum listener helper. `test_store_memory_endpoint` must POST the spec payload, assert `201`, deserialize the complete `MemoryRecord`, and verify database readback.

- [ ] **Step 3: Run the store HTTP test and verify RED**

Run: `docker compose exec -T memory_api cargo test test_store_memory_endpoint`
Expected: FAIL at compilation because the application state, router, and store route do not exist.

- [ ] **Step 4: Implement the shared client, service, route, and executable**

Refactor Ollama infrastructure to expose a cloneable `OllamaClient` while preserving the existing free function and timeout test. Add serializable `MemoryRecord`, `AppState`, `router`, `MemoryService::store`, the store handler with `201`, error mapping, and `main.rs`. Configure `memory_api` with `cargo run` and loopback port `3000`.

- [ ] **Step 5: Run store and prior client tests**

Run: `docker compose exec -T memory_api cargo test test_store_memory_endpoint`
Run: `docker compose exec -T memory_api cargo test generate_embedding`
Expected: all selected tests pass.

### Task 2: Search Endpoint and Validation

**Files:**
- Modify: `src/routes/memory.rs`
- Modify: `src/services/memory_service.rs`
- Modify: `tests/http_memory.rs`

**Interfaces:**
- Consumes: application scaffold and shared service from Task 1.
- Produces: `POST /memory/search` and whitespace-aware `project_id` validation for both endpoints.

- [ ] **Step 1: Write the failing search and validation tests**

Add `test_search_memory_endpoint`: seed project and metadata variants directly in `memory_http_test`, mock Ollama, call the public search route, and assert only the matching full record is returned. Add `test_empty_project_id_returns_bad_request` for store and search, proving `400` and zero database writes without a reachable Ollama server.

- [ ] **Step 2: Run the new tests and verify RED**

Run: `docker compose exec -T memory_api cargo test test_search_memory_endpoint`
Run: `docker compose exec -T memory_api cargo test test_empty_project_id_returns_bad_request`
Expected: search fails because the route is absent; validation fails with a non-400 status.

- [ ] **Step 3: Implement search and validation**

Add service search orchestration, default limit 10, optional metadata forwarding, and whitespace validation before embedding calls. Add the search handler with `200` and preserve `502`/`500` error mapping.

- [ ] **Step 4: Run the complete HTTP suite**

Run: `docker compose exec -T memory_api cargo test --test http_memory`
Expected: all three HTTP tests pass with zero failures.

### Task 3: Full Verification and Status

**Files:**
- Modify: `BACKLOG.md`
- Modify: `AGENT.md`

**Interfaces:**
- Consumes: all API behavior from Tasks 1-2.
- Produces: verified Slice 4 status and Slice 5 pending.

- [ ] **Step 1: Format and run all checks**

Run: `docker compose exec -T memory_api cargo fmt`
Run: `docker compose exec -T memory_api cargo test`
Expected: all nine tests and doc-tests pass with zero failures.

Run: `docker compose exec -T memory_api cargo check`
Run: `docker compose --env-file .env.example config -q`
Expected: both pass.

- [ ] **Step 2: Start and smoke-test the real API**

Start `memory_api` with Compose. POST `{"project_id":"health-check","query":"hello","limit":1}` to `http://127.0.0.1:3000/memory/search` using `ctx_execute`; expect `200` and an empty list. This exercises real Ollama without inserting records.

- [ ] **Step 3: Confirm development-data isolation and update status**

Verify `memory.agent_memory` remains at its baseline count. Mark only the five Slice 4 tasks `[x]`; update `BACKLOG.md` and `AGENT.md` to the active Slice 4 branch, Slice 4 completed, and Slice 5 pending.

- [ ] **Step 4: Inspect the final workspace**

Run: `git diff --check && git status --short`
Expected: no whitespace errors or unintended runtime, secret, cache, or scratch files.

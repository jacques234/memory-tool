# Slice 2 Base Persistence Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Store and query raw vector memories through sqlx against a real isolated PostgreSQL database.

**Architecture:** Pure domain records use standard Rust and Serde JSON types. Infrastructure converts between `MemoryRecord` and PostgreSQL rows using `pgvector::Vector`; integration tests run migrations in `memory_test` and serialize cleanup.

**Tech Stack:** Rust 2021, sqlx, PostgreSQL, pgvector, UUID, Serde JSON, Tokio.

**Spec:** `docs/superpowers/specs/2026-10-29-slice-2-persistencia-base-design.md`

## Global Constraints

- Never run destructive test setup against the development `memory` database.
- Use `project_id = "default"` internally; no project or metadata filtering yet.
- Keep domain types independent from infrastructure conversion code.
- Watch each operation's test fail before implementing that operation.
- Do not use `.unwrap()` in production code.
- Do not create Git commits unless the user explicitly requests them.

## Review Focus

- Database isolation: every integration connection must use `TEST_DATABASE_URL` pointing to `memory_test`.
- Vector mapping: all test embeddings must have 768 finite values and survive a database round trip.
- Search semantics: results must use cosine `<=>`, nearest-first ordering, and the requested limit.
- Test concurrency: cleanup must hold the async database lock for the complete test.

---

### Task 1: Store Memories

**Files:**
- Modify: `Cargo.toml`
- Modify: `docker-compose.yml`
- Create: `src/domain/mod.rs`
- Create: `src/domain/models.rs`
- Modify: `src/lib.rs`
- Create: `src/infrastructure/database.rs`
- Modify: `src/infrastructure/mod.rs`
- Create: `tests/persistence.rs`

**Interfaces:**
- Consumes: existing `agent_memory` migration and running PostgreSQL service.
- Produces: `MemoryRecord`; `store_memory(pool: &PgPool, content: &str, embedding: &[f32], metadata: &Value) -> Result<MemoryRecord, Error>`; shared `test_pool()` and `DB_LOCK` for Task 2.

- [ ] **Step 1: Configure dependencies and the isolated test database**

Add sqlx `0.8` with `postgres`, `uuid`, `json`, `macros`, `migrate`, and `runtime-tokio-rustls`; add `pgvector = "0.4"`, `uuid = "1"`, and Tokio's `sync` feature. Set `TEST_DATABASE_URL=postgresql://memory:memory@postgres:5432/memory_test` for `memory_api`.

Create `memory_test` only if it is absent, using the PostgreSQL container's `postgres` administrative database. Recreate `memory_api` to receive the new environment. Record the development-table baseline with `docker compose exec -T postgres psql -U memory -d memory -tAc "SELECT count(*) FROM agent_memory;"`.

- [ ] **Step 2: Write the failing store test and shared test setup**

In `tests/persistence.rs`, create an async `DB_LOCK`, a `test_pool()` helper that connects only to `TEST_DATABASE_URL` and runs `sqlx::migrate!("./migrations")`, and `test_store_memory_persists_record`. Hold the lock, truncate only `memory_test.agent_memory`, store one 768-value record, and assert its fields plus a direct database readback.

- [ ] **Step 3: Run the store test and verify RED**

Run: `docker compose exec -T memory_api cargo test test_store_memory_persists_record`
Expected: FAIL at compilation because `store_memory` does not exist.

- [ ] **Step 4: Implement the domain record and store operation**

Define `MemoryRecord` with the exact fields from the spec and export `domain`. Implement `store_memory` with `project_id = "default"` and a `RETURNING` query. Convert `pgvector::Vector` to `Vec<f32>` in infrastructure so the domain remains independent.

- [ ] **Step 5: Run the store test and verify GREEN**

Run: `docker compose exec -T memory_api cargo test test_store_memory_persists_record`
Expected: PASS, one test.

### Task 2: Search Similar Memories

**Files:**
- Modify: `src/infrastructure/database.rs`
- Modify: `tests/persistence.rs`

**Interfaces:**
- Consumes: `MemoryRecord`, `store_memory`, `test_pool()`, and `DB_LOCK` from Task 1.
- Produces: `search_similar(pool: &PgPool, embedding: &[f32], limit: i64) -> Result<Vec<MemoryRecord>, Error>`.

- [ ] **Step 1: Write the failing similarity search test**

Add `test_search_similar_returns_nearest_first`. Under the same lock and isolated cleanup, store an exact match, a closer non-exact match, and a farther 768-value embedding. Search beside the exact match with limit 2 and assert result count and content order.

- [ ] **Step 2: Run the search test and verify RED**

Run: `docker compose exec -T memory_api cargo test test_search_similar_returns_nearest_first`
Expected: FAIL at compilation because `search_similar` does not exist.

- [ ] **Step 3: Implement cosine similarity search**

Select memory fields, bind the query vector, order by `embedding <=> $1`, bind `limit`, and reuse the infrastructure row conversion from `store_memory`.

- [ ] **Step 4: Run the search test and verify GREEN**

Run: `docker compose exec -T memory_api cargo test test_search_similar_returns_nearest_first`
Expected: PASS, one test.

### Task 3: Full Verification and Status

**Files:**
- Modify: `BACKLOG.md`
- Modify: `AGENT.md`

**Interfaces:**
- Consumes: all prior slices and Slice 2 operations.
- Produces: verified Slice 2 status and Slice 3 as the next pending unit.

- [ ] **Step 1: Format and run all checks**

Run: `docker compose exec -T memory_api cargo fmt`
Run: `docker compose exec -T memory_api cargo test`
Expected: all unit, integration, and doc tests pass with zero failures.

Run: `docker compose exec -T memory_api cargo check`
Expected: PASS without errors.

Run: `docker compose --env-file .env.example config -q`
Expected: PASS with no output.

- [ ] **Step 2: Confirm database isolation**

Run: `docker compose exec -T postgres psql -U memory -d memory -tAc "SELECT count(*) FROM agent_memory;"`
Expected: the count is unchanged from before the Slice 2 tests; test operations occurred only in `memory_test`.

- [ ] **Step 3: Update project status**

Mark only the five Slice 2 tasks `[x]`; update `BACKLOG.md` and `AGENT.md` to the active Slice 2 branch, Slice 2 completed, and Slice 3 pending.

- [ ] **Step 4: Inspect the final workspace**

Run: `git diff --check && git status --short`
Expected: no whitespace errors; only intended files are modified or untracked, with no `.env`, `target/`, or scratch artifacts.

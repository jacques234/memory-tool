# Slice 3 Project Namespaces Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Enforce project isolation in vector persistence and support optional JSONB metadata containment filters.

**Architecture:** The existing infrastructure functions gain explicit project parameters. One parameterized query applies project and optional metadata predicates before cosine ordering; integration tests remain isolated in `memory_test`.

**Tech Stack:** Rust 2021, sqlx, PostgreSQL JSONB, pgvector, Tokio.

**Spec:** `docs/superpowers/specs/2026-10-29-slice-3-persistencia-avanzada-design.md`

## Global Constraints

- Use the exact public signatures from the spec.
- Use `memory_test` and hold `DB_LOCK` for each complete destructive test.
- Add no dependencies, migrations, services, routes, or metadata operators beyond `@>`.
- Watch each new test fail before implementing its rule.
- Do not use `.unwrap()` in production code or commit without explicit authorization.

## Review Focus

- Cross-project isolation: a globally closer `proyecto-B` vector must not appear in a `proyecto-A` search.
- Optional filtering: `None` must not exclude records based on metadata.
- Combined filtering: project and metadata predicates must both apply before vector ordering.
- Existing behavior: prior store and search tests must keep passing with explicit `default` projects and `None` filters.

---

### Task 1: Project Filtering

**Files:**
- Modify: `src/infrastructure/database.rs`
- Modify: `tests/persistence.rs`

**Interfaces:**
- Consumes: existing base persistence functions and isolated test setup.
- Produces: the spec's `store_memory` and five-argument `search_similar` signatures with required `project_id`.

- [ ] **Step 1: Write the failing project-filter test**

Add `test_search_filters_by_project_id` using the new signatures. Store a globally closer vector for `proyecto-B` and a farther one for `proyecto-A`; search `proyecto-A` and assert that only A's content is returned. Update prior test calls with `default` and `None` only as needed to express the intended new API.

- [ ] **Step 2: Run the project test and verify RED**

Run: `docker compose exec -T memory_api cargo test test_search_filters_by_project_id`
Expected: FAIL at compilation because the new function signatures are not implemented.

- [ ] **Step 3: Implement required project parameters**

Bind `project_id` during insert instead of the hardcoded `default`. Add `WHERE project_id = $1` to search, preserving vector order and limit. Keep the optional metadata parameter in the exact spec order; initially it may preserve unfiltered behavior only until Task 2.

- [ ] **Step 4: Run project and prior persistence tests**

Run: `docker compose exec -T memory_api cargo test --test persistence`
Expected: all three persistence tests pass with zero failures.

### Task 2: Optional Metadata Filtering

**Files:**
- Modify: `src/infrastructure/database.rs`
- Modify: `tests/persistence.rs`

**Interfaces:**
- Consumes: project-aware functions and test setup from Task 1.
- Produces: `metadata_filter: Option<&Value>` implemented with JSONB `@>` containment.

- [ ] **Step 1: Write the failing metadata-filter test**

Add `test_search_filters_by_metadata`. In one project, store records with matching and nonmatching metadata; call `search_similar` with a JSON object filter and assert only the matching content is returned. Existing calls with `None` already cover disabled filtering.

- [ ] **Step 2: Run the metadata test and verify RED**

Run: `docker compose exec -T memory_api cargo test test_search_filters_by_metadata`
Expected: FAIL because matching and nonmatching records are not filtered correctly.

- [ ] **Step 3: Implement JSONB containment**

Use `project_id = $1 AND ($4::jsonb IS NULL OR metadata @> $4)`, then `ORDER BY embedding <=> $2 LIMIT $3`. Bind project, vector, limit, and optional filter in that order without constructing SQL from user input.

- [ ] **Step 4: Run metadata and prior persistence tests**

Run: `docker compose exec -T memory_api cargo test --test persistence`
Expected: all four persistence tests pass with zero failures.

### Task 3: Full Verification and Status

**Files:**
- Modify: `BACKLOG.md`
- Modify: `AGENT.md`

**Interfaces:**
- Consumes: all project and metadata behavior from Tasks 1-2.
- Produces: verified Slice 3 status and Slice 4 pending.

- [ ] **Step 1: Format and run all checks**

Run: `docker compose exec -T memory_api cargo fmt`
Run: `docker compose exec -T memory_api cargo test`
Expected: all six tests and doc-tests pass with zero failures.

Run: `docker compose exec -T memory_api cargo check`
Run: `docker compose --env-file .env.example config -q`
Expected: both pass without errors.

- [ ] **Step 2: Confirm development-data isolation**

Run: `docker compose exec -T postgres psql -U memory -d memory -tAc "SELECT count(*) FROM agent_memory;"`
Expected: 0, unchanged from the Slice 2 baseline.

- [ ] **Step 3: Update project status**

Mark only the four Slice 3 tasks `[x]`; update `BACKLOG.md` and `AGENT.md` to the active Slice 3 branch, Slice 3 completed, and Slice 4 pending.

- [ ] **Step 4: Inspect the final workspace**

Run: `git diff --check && git status --short`
Expected: no whitespace errors or unintended runtime, secret, cache, or scratch files.

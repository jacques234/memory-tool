# Slice 6 Hybrid Search Implementation Plan

**Goal:** Upgrade memory search to hybrid retrieval (PostgreSQL Full-Text Search + pgvector similarity fused with RRF and a `0.48` cosine distance threshold).

**Architecture:** `migrations/002_hybrid_search.sql` adds the composite GIN index (`spanish` + `simple`). `database::search_hybrid` runs a single SQL query with two CTEs (`semantic` and `lexical`) filtered by `project_id` and `metadata`, fused with `FULL OUTER JOIN` and ordered by `COALESCE(1.0 / (60 + sem_rank), 0) + COALESCE(1.0 / (60 + lex_rank), 0) DESC`. `MemoryService::search` calls `search_hybrid`.

**Tech Stack:** Rust 2021, sqlx, PostgreSQL Full-Text Search (`tsvector`/`tsquery`/GIN), pgvector.

**Spec:** `docs/superpowers/specs/2026-10-29-slice-6-busqueda-hibrida-design.md`

---

### Task 1: Persistence hybrid search (`search_hybrid`)

**Files:** `migrations/002_hybrid_search.sql`, `src/infrastructure/database.rs`, `tests/persistence.rs`

- [x] Write failing persistence tests:
  - `test_search_hybrid_excludes_distant_unrelated_records` (cosine distance > 0.48 and no lexical match returns empty).
  - `test_search_hybrid_boosts_and_rescues_keyword_matches` (exact code/word match rescues a record and ranks a dual match first).
- [x] Add `migrations/002_hybrid_search.sql` and implement `search_hybrid` in `src/infrastructure/database.rs`.

### Task 2: Service and HTTP integration

**Files:** `src/services/memory_service.rs`, `tests/http_memory.rs`, `openapi.json`, `BACKLOG.md`, `AGENT.md`

- [x] Write failing HTTP test in `tests/http_memory.rs` proving `/memory/search` returns `[]` for a distant unrelated query and finds exact keyword matches.
- [x] Wire `MemoryService::search` to `database::search_hybrid` and verify all suites pass.

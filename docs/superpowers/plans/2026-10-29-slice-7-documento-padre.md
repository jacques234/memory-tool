# Slice 7 Parent-Document Retrieval Implementation Plan

**Goal:** Automatically index child chunks for multi-paragraph or long memories and return deduplicated parent documents in `search_hybrid`.

**Architecture:** `migrations/003_parent_document.sql` adds `parent_id`. `database::store_child_memory` inserts child rows. `database::search_hybrid` aggregates semantic and lexical hits by `COALESCE(parent_id, id)` so child hits resolve to their parent record. `MemoryService::store` splits multi-paragraph/long texts into chunks and stores child rows only when 2+ chunks exist.

**Spec:** `docs/superpowers/specs/2026-10-29-slice-7-documento-padre-design.md`

---

### Task 1: Persistence parent-child storage and deduplicated retrieval

**Files:** `migrations/003_parent_document.sql`, `src/infrastructure/database.rs`, `tests/persistence.rs`

- [x] Write failing test `test_search_hybrid_returns_parent_document_from_child_chunk_without_duplicates`.
- [x] Add `migrations/003_parent_document.sql`, implement `store_child_memory`, and update `search_hybrid` to group by `COALESCE(parent_id, id)`.

### Task 2: Automatic chunking in `MemoryService::store`

**Files:** `src/services/memory_service.rs`, `tests/http_memory.rs`, `BACKLOG.md`, `AGENT.md`

- [x] Write failing test in `tests/http_memory.rs` proving short texts store 1 row while multi-paragraph summaries store parent + child rows and return only the parent on search.
- [x] Implement `split_into_chunks` and child storage in `MemoryService::store`.

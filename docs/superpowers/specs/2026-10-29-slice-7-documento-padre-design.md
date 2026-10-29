# Slice 7: Parent-Document Retrieval

## Intent

Allow storing both short atomic memories and multi-paragraph decisions or session summaries: search evaluates focused child chunks for high precision while always returning the complete, deduplicated parent document.

## Goals

- Add `migrations/003_parent_document.sql` with `parent_id UUID REFERENCES agent_memory(id) ON DELETE CASCADE` and its index.
- Add `database::store_child_memory` to persist child chunks linked to a parent record.
- Update `database::search_hybrid` to group candidate hits by `COALESCE(parent_id, id)` before ranking and return only parent records without duplicates.
- Update `MemoryService::store` to keep short single-paragraph memories as a single row (`parent_id = NULL`) and automatically split multi-paragraph or long texts (`> 300` chars) into child chunks with their own embeddings.
- Verify with persistence and HTTP tests that a detail buried in one chunk of a long summary rescues the full parent document and never returns child rows or duplicates.

## Non-goals

- No changes to the HTTP or MCP request/response schemas.
- No recursive (grandchild) hierarchy beyond parent -> child chunks.

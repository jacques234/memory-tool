# Slice 8 Out-of-DB Cross-Encoder Re-ranking Implementation Plan

**Goal:** Re-rank multi-candidate hybrid search results outside PostgreSQL using `OllamaClient::rerank_documents` (`qwen2.5:0.5b` with JSON schema output) and filter out negated or low-relevance candidates (`score < 3.0`).

**Architecture:** `OllamaClient::rerank_documents` sends all candidate texts with the query in a single `/api/generate` call constrained by JSON Schema. `MemoryService::search` fetches up to `(limit * 3).clamp(10, 30)` candidates from `database::search_hybrid`, skips re-ranking when `<= 1` candidate is returned, and otherwise applies cross-encoder filtering (`>= 3.0`), sorting, and truncation to `limit`.

**Spec:** `docs/superpowers/specs/2026-10-29-slice-8-reranking-design.md`

---

### Task 1: Cross-Encoder re-ranking in `OllamaClient` and `MemoryService`

**Files:** `src/infrastructure/ollama_client.rs`, `src/services/memory_service.rs`, `tests/http_memory.rs`, `.env.example`, `BACKLOG.md`, `AGENT.md`

- [x] Write failing HTTP test `test_search_memory_reranks_and_filters_discarded_decisions_outside_db` in `tests/http_memory.rs`.
- [x] Implement `OllamaClient::rerank_documents` and two-stage re-ranking in `MemoryService::search`.
- [x] Verify all unit/integration tests pass and test live against `qwen2.5:0.5b` in Ollama.

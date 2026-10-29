# Slice 8: Out-of-DB Cross-Encoder Re-ranking

## Intent

Add a second-stage re-ranking pass outside PostgreSQL that evaluates `(query, candidate_document)` pairs jointly using a lightweight multilingual model in Ollama (`qwen2.5:0.5b`, grammar-constrained JSON output) to resolve negations, discarded decisions, and fine semantic nuances without adding new containers or native dependencies.

## Goals

- Add `OllamaClient::rerank_documents(query, documents)` using `/api/generate` with structured JSON schema output (`scores: [{index, score}]`) and `temperature: 0.0`.
- Fetch a wider candidate window (`(limit * 3).clamp(10, 30)`) from `database::search_hybrid` in `MemoryService::search`.
- Short-circuit when `candidates.len() <= 1` (zero extra latency).
- When 2+ candidates exist, re-rank them outside the DB, discard candidates with relevance score `< 3.0`, order by score descending (breaking ties by RRF order), and truncate to `limit`.
- Fall back gracefully to PostgreSQL RRF + Time-Weighted Decay order if the reranker call fails.

## Non-goals

- No new Docker containers or Rust crates.
- No changes to the HTTP or MCP request/response schemas.

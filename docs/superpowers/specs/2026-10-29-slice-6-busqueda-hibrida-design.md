# Slice 6: Hybrid Search (Full-Text + Vector with RRF and Distance Threshold)

## Intent

Combine PostgreSQL full-text search (exact words, technical identifiers, Spanish stems) with pgvector semantic similarity using Reciprocal Rank Fusion (RRF), and discard unrelated vector matches beyond a calibrated cosine distance cutoff (`0.48`).

## Goals

- Add `migrations/002_hybrid_search.sql` with a GIN full-text index over `to_tsvector('spanish', content) || to_tsvector('simple', content)`.
- Implement `database::search_hybrid` combining lexical ranking (`ts_rank_cd`), semantic distance (`embedding <=> $3 <= 0.48`), and a 30-day half-life time-weighted decay bonus (`0.005 / (1.0 + age_days / 30.0)`) via RRF (`1.0 / (60.0 + rank)`).
- Preserve `database::search_similar` unchanged for backward compatibility with existing persistence tests.
- Route `MemoryService::search` (and therefore `POST /memory/search` and MCP `memory_search`) through `database::search_hybrid`.
- Prove with tests that unrelated queries return `[]` and that exact keyword matches rescue/boost relevant records.

## Non-goals

- No changes to request/response JSON schemas on `/memory/store` or `/memory/search`.
- No external search engines or new Rust crates.
- No changes to `search_similar` signature or behavior.

## Constraints

- Enforce `project_id` and optional `metadata @>` filtering in both lexical and semantic candidate sets before ranking.
- Use `plainto_tsquery('spanish', $2)` combined with `|` (OR across meaningful stems) and fall back to `plainto_tsquery('simple', $2)` when a query consists solely of Spanish stop words or symbols.
- Do not use `.unwrap()` in production code.

# Slice 1: Ollama Client

## Intent

Create the first Rust library unit: an asynchronous Ollama client that converts text into an embedding vector, proved by a deterministic test.

## Goals

- Configure Rust 2021 with `reqwest`, `tokio`, `serde`, and `serde_json`.
- Expose `generate_embedding(text: &str) -> Result<Vec<f32>, Error>` from `src/infrastructure/ollama_client.rs`.
- Read `OLLAMA_HOST`, defaulting to `http://127.0.0.1:11434`.
- Call Ollama's `/api/embed` endpoint with model `nomic-embed-text`.
- Apply a 30-second total request timeout.
- Verify `test_generate_embedding_returns_vector` against a local mock HTTP server, including the request method, path, model, and input.

## Non-goals

- No database models, persistence, Axum routes, or MCP adapter.
- No retry policy, caching, batching, or additional public client API.
- No new dependencies beyond the four authorized crates and their transitive dependencies.

## Constraints

- Follow strict TDD: the public-interface test must fail before implementation.
- Do not use `.unwrap()` in production code.
- Keep infrastructure separate from future domain and service layers.
- Preserve the existing Docker environment and Slice 0 behavior.

## Approaches

1. **Local mock server (selected):** the test starts a temporary TCP server, points `OLLAMA_HOST` at it, and asserts the returned vector. This is deterministic and exercises the real HTTP client.
2. **Live Ollama integration:** call the running container directly. Rejected for the required unit test because it is slower and depends on external runtime state; the real service was already smoke-tested in Slice 0.

## Planned files

- `Cargo.toml`: package and authorized dependencies.
- `src/lib.rs` and `src/infrastructure/mod.rs`: library module exports.
- `src/infrastructure/ollama_client.rs`: HTTP client, response types, and error alias.
- `tests/generate_embedding.rs`: mock server and required public-interface test.
- `BACKLOG.md` and `AGENT.md`: status updates only after verification.

## Verification

- Run the required test before implementation and confirm it fails because the client does not exist.
- Run `cargo test test_generate_embedding_returns_vector` after implementation.
- Run the full `cargo test` suite and `cargo check`.
- Verify Slice 0's Compose configuration remains valid.

# Slice 1 Ollama Client Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Implement and test an asynchronous Rust function that returns embeddings from Ollama.

**Architecture:** A library exports the infrastructure client. The public function reads `OLLAMA_HOST`, posts to `/api/embed`, and deserializes the first embedding; the required test uses a temporary local HTTP server.

**Tech Stack:** Rust 2021, Tokio, Reqwest, Serde, Serde JSON.

**Spec:** `docs/superpowers/specs/2026-10-29-slice-1-cliente-ollama-design.md`

## Global Constraints

- Use only `reqwest`, `tokio`, `serde`, and `serde_json` as direct dependencies.
- Implement no persistence, Axum, MCP, retries, caching, or batching.
- Watch the required public-interface test fail before writing client implementation.
- Do not use `.unwrap()` in production code.
- Do not create Git commits unless the user explicitly requests them.

## Review Focus

- Configured endpoint: the test must prove the client uses `OLLAMA_HOST` by directing it to the mock server.
- Ollama response shape: the mock returns `embeddings[0]` and the test asserts the exact 768-value result.
- Async runtime: the required test runs under Tokio and exercises real Reqwest HTTP behavior.

---

### Task 1: Ollama Embedding Client

**Files:**
- Create: `Cargo.toml`
- Create: `src/lib.rs`
- Create: `src/infrastructure/mod.rs`
- Create: `src/infrastructure/ollama_client.rs`
- Create: `tests/generate_embedding.rs`
- Modify: `BACKLOG.md`
- Modify: `AGENT.md`

**Interfaces:**
- Consumes: running Ollama service for later integration; local mock HTTP for the deterministic test.
- Produces: `memory_tool::infrastructure::ollama_client::generate_embedding(text: &str) -> Result<Vec<f32>, Error>` and `Error = Box<dyn std::error::Error + Send + Sync>`.

- [ ] **Step 1: Configure the package and write the failing public-interface test**

Create `Cargo.toml` for package `memory_tool`, edition 2021, with `reqwest` (`json`), `tokio` (`macros`, `rt-multi-thread`), `serde` (`derive`), and `serde_json`.

Create `tests/generate_embedding.rs` with `#[tokio::test] async fn test_generate_embedding_returns_vector()`. Bind a `std::net::TcpListener` to `127.0.0.1:0`, set `OLLAMA_HOST` to its address, and serve one HTTP response containing `nomic-embed-text` and one 768-value embedding. Call the public function and assert the vector length and values.

- [ ] **Step 2: Run the required test and verify RED**

Run: `cargo test test_generate_embedding_returns_vector`
Expected: FAIL at compilation because the `memory_tool` client library does not exist.

- [ ] **Step 3: Implement the minimal library client**

Export `infrastructure::ollama_client` through `src/lib.rs` and `src/infrastructure/mod.rs`.

In `ollama_client.rs`, define `pub type Error = Box<dyn std::error::Error + Send + Sync>` and the exact public function from Interfaces. Read `OLLAMA_HOST` with default `http://127.0.0.1:11434`; POST JSON `{ "model": "nomic-embed-text", "input": text }` to `/api/embed` with a 30-second total timeout; call `error_for_status`; deserialize `embeddings`; return the first vector or an `InvalidData` error if absent. Verify the request contract and timeout with delayed mock responses.

- [ ] **Step 4: Run the required test and verify GREEN**

Run: `cargo test test_generate_embedding_returns_vector`
Expected: PASS, one test.

- [ ] **Step 5: Run the complete Rust and compatibility checks**

Run: `cargo test`
Expected: all tests pass with zero failures.

Run: `cargo check`
Expected: PASS without errors.

Run: `docker compose --env-file .env.example config -q`
Expected: PASS with no output, proving Slice 0 configuration remains valid.

- [ ] **Step 6: Update project status**

Mark only the four Slice 1 tasks `[x]` in `BACKLOG.md`; update its current status and `AGENT.md` to Slice 1 completed and Slice 2 pending. Keep the active branch name unchanged.

- [ ] **Step 7: Inspect the final workspace**

Run: `git status --short`
Expected: only intended Slice 1 files are modified or untracked; `.env`, Cargo caches, and scratch files are absent.

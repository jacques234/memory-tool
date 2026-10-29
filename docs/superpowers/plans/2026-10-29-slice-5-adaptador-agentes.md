# Slice 5 Agent Adapter Implementation Plan

**Goal:** Expose memory storage and search to MCP clients through a stdio MCP server backed by the HTTP API, and publish the HTTP contract as OpenAPI.

**Architecture:** `infrastructure::memory_api_client::MemoryApiClient` performs HTTP calls to the API. `mcp::McpServer` maps JSON-RPC messages to tool calls; `mcp::run_stdio` owns the stdin/stdout loop. `src/bin/memory_mcp.rs` only wires environment and the loop.

**Tech Stack:** Rust 2021, Tokio (async stdio), Reqwest, Serde JSON.

**Spec:** `docs/superpowers/specs/2026-10-29-slice-5-adaptador-agentes-design.md`

## Global Constraints

- No new crates; enable only the Tokio features required for stdio.
- The MCP adapter never imports `services/` or `database`.
- stdout carries only JSON-RPC; `cargo run` still starts the API.
- Watch each new test fail before implementing it.

## Review Focus

- Protocol correctness: ids echoed, notifications unanswered, error codes per spec.
- Tool results omit embeddings and flag API failures with `isError`.
- `openapi.json` matches the real handlers (fields, default `limit`, status codes).

---

### Task 1: MCP protocol and tools

**Files:** `Cargo.toml`, `src/lib.rs`, `src/infrastructure/mod.rs`, `src/infrastructure/memory_api_client.rs`, `src/mcp/mod.rs`, `src/mcp/tools.rs`, `tests/mcp_server.rs`

- [x] Write failing tests: initialize, tools/list, store/search forwarding, API error as `isError`, unknown tool, unknown method, notification, parse error.
- [x] Implement `MemoryApiClient`, `McpServer`, and tool definitions until green.

### Task 2: stdio binary

**Files:** `Cargo.toml`, `src/bin/memory_mcp.rs`, `tests/mcp_server.rs`

- [x] Write failing test spawning `memory_mcp` and exchanging `initialize` and `tools/list`.
- [x] Implement `run_stdio` and the binary; set `default-run`.

### Task 3: OpenAPI and documentation

**Files:** `openapi.json`, `tests/openapi.rs`, `docs/agent-integration.md`, `BACKLOG.md`, `AGENT.md`

- [x] Write failing OpenAPI contract test; add `openapi.json` until green.
- [x] Document payloads and Claude/Cursor/Kiro configuration; smoke-test against the running API.

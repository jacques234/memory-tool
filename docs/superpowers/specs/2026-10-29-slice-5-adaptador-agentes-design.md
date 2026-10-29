# Slice 5: Agent Adapter (MCP / CLI)

## Intent

Let MCP clients (Claude Desktop, Claude Code, Cursor, Kiro) store and search memories through a stdio MCP server that calls the existing HTTP API, and publish a machine-readable OpenAPI contract for HTTP integrations.

## Goals

- Add a `memory_mcp` binary that speaks MCP over stdio (newline-delimited JSON-RPC 2.0).
- Expose two tools: `memory_store` and `memory_search`, forwarding to `POST /memory/store` and `POST /memory/search`.
- Read the API base URL from `MEMORY_API_URL` (default `http://127.0.0.1:8088`).
- Publish `openapi.json` (OpenAPI 3.1) describing the existing HTTP contract exactly.
- Document exact tool payloads and client configuration for Claude, Cursor, and Kiro in `docs/agent-integration.md`.

## Non-goals

- No changes to the HTTP API, persistence, or Ollama behavior.
- No MCP resources, prompts, sampling, HTTP/SSE transport, or JSON-RPC batching.
- No authentication or new third-party crates (no MCP SDK).

## Constraints

- The MCP server is a client adapter: it depends on the HTTP API, never on `services/` or the database directly.
- stdout carries only JSON-RPC messages; diagnostics go to stderr.
- `cargo run` keeps starting the API (`default-run = "memory_tool"`).
- Do not use `.unwrap()` in production code.

## Approaches

1. **Hand-written minimal MCP over stdio with existing crates (selected):** `serde_json`, `tokio`, and `reqwest` already cover JSON-RPC, async stdio, and HTTP. Small, dependency-free, and fully testable.
2. **Official Rust MCP SDK:** less protocol code, but adds a new dependency outside the authorized stack for two tools.

## MCP Contract

- `initialize`: echoes a supported `protocolVersion` (`2025-06-18`, `2025-03-26`, `2024-11-05`), otherwise answers `2025-06-18`; advertises `capabilities.tools`; `serverInfo.name` is `memory-tool`.
- `notifications/initialized` and other notifications produce no response. `ping` returns `{}`.
- `tools/list` returns both tools with JSON Schema `inputSchema`.
- `tools/call` returns `{"content":[{"type":"text","text":...}],"isError":bool}`.
  - Success: the API record(s) as JSON text **without the `embedding` field**, which would waste agent context (768 floats per record).
  - API non-2xx or connection failures: `isError: true` with the status and API error message.
  - Unknown tool or invalid arguments: JSON-RPC error `-32602`.
- Unknown method: `-32601`. Unparseable line: `-32700` with `id: null`. Non-object message: `-32600`.

## Verification

- Protocol tests drive `McpServer::handle_message` against a mock HTTP API and assert forwarded request bodies and tool results.
- A stdio test spawns the compiled `memory_mcp` binary and checks that stdout carries only valid JSON-RPC responses.
- An OpenAPI test checks paths, required fields, defaults, and response codes against the HTTP contract.
- Run the full Rust suite, `cargo fmt --check`, and an MCP smoke test (`initialize`, `tools/list`, `memory_search`) against the running API that writes no records.

# Agent Integration (MCP and HTTP)

The memory API can be used by agents in two ways:

- **MCP (recommended for Claude, Cursor, Kiro):** the `memory_mcp` binary is a stdio MCP server exposing two tools, `memory_store` and `memory_search`. It forwards every call to the HTTP API.
- **HTTP:** any client can call the API directly. The exact contract is in [`openapi.json`](../openapi.json) (OpenAPI 3.1).

```text
Agent client ──stdio JSON-RPC──▶ memory_mcp ──HTTP──▶ memory_api (Axum) ──▶ Ollama + PostgreSQL
```

## 1. Start the stack and build the MCP server

```powershell
docker compose up -d memory_api          # API on http://127.0.0.1:8088 (first start compiles)
docker compose exec memory_api cargo build --bin memory_mcp
```

The MCP binary is then available inside the container at `/app/target/debug/memory_mcp`. All client configurations below launch it with:

```text
docker compose -f C:/Tools/memory-tool/docker-compose.yml exec -T memory_api /app/target/debug/memory_mcp
```

`-T` disables the TTY so stdin/stdout carry only JSON-RPC. Adjust the `-f` path to your checkout. The `memory_api` service must be running.

| Variable | Default | Purpose |
|---|---|---|
| `MEMORY_API_URL` | `http://127.0.0.1:8088` | Base URL of the HTTP API used by `memory_mcp`. Inside the container the default already reaches the API. |

**Native alternative:** with a local Rust toolchain, `cargo build --release --bin memory_mcp` produces `target/release/memory_mcp(.exe)`. Use that path as `command` (no `args`) and set `MEMORY_API_URL` to `http://127.0.0.1:8088`, the API port published by Docker Compose.

## 2. Client configuration

All three clients use the same `mcpServers` shape.

```json
{
  "mcpServers": {
    "memory-tool": {
      "command": "docker",
      "args": [
        "compose", "-f", "C:/Tools/memory-tool/docker-compose.yml",
        "exec", "-T", "memory_api", "/app/target/debug/memory_mcp"
      ]
    }
  }
}
```

| Client | Where to put it |
|---|---|
| Claude Desktop | `%APPDATA%\Claude\claude_desktop_config.json` (Windows) or `~/Library/Application Support/Claude/claude_desktop_config.json` (macOS). Restart Claude Desktop. |
| Claude Code | `.mcp.json` at the project root, or run `claude mcp add memory-tool -- docker compose -f C:/Tools/memory-tool/docker-compose.yml exec -T memory_api /app/target/debug/memory_mcp`. |
| Cursor | `.cursor/mcp.json` in the project, or `~/.cursor/mcp.json` for every project. |
| Kiro | `.kiro/settings/mcp.json` in the workspace, or `~/.kiro/settings/mcp.json` for the user. Kiro also accepts `"disabled": false` and `"autoApprove": ["memory_search"]` per server. |
| Kimi Code | `.kimi-code/mcp.json` in the project, or `~/.kimi-code/mcp.json` for every project. Start a new session, trust the workspace when prompted, and use `/mcp` to check the connection. |

## 3. Tools

The server advertises both tools through `tools/list` (MCP protocol versions `2025-06-18`, `2025-03-26`, `2024-11-05`).

### `memory_store`

Stores text for a project. The text is embedded with Ollama and saved in PostgreSQL.

Input (`inputSchema`):

| Field | Type | Required | Notes |
|---|---|---|---|
| `project_id` | string | yes | Namespace; must not be empty or whitespace. |
| `content` | string | yes | Text to remember; must not be empty or whitespace. |
| `metadata` | object | no | Stored with the memory and usable as a search filter. Defaults to `{}`. |

Example `tools/call` request:

```json
{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"memory_store","arguments":{"project_id":"memory-tool","content":"The API listens on port 8088.","metadata":{"source":"notes"}}}}
```

Example result. `text` holds the stored record as JSON:

```json
{"jsonrpc":"2.0","id":3,"result":{"content":[{"type":"text","text":"{\"content\":\"The API listens on port 8088.\",\"id\":\"6f1c1a52-6a59-4c2e-9d55-0c3c4f0b9a10\",\"metadata\":{\"source\":\"notes\"},\"project_id\":\"memory-tool\"}"}],"isError":false}}
```

### `memory_search`

Semantic search inside one project, most similar first.

| Field | Type | Required | Notes |
|---|---|---|---|
| `project_id` | string | yes | Only this project's memories are returned. |
| `query` | string | yes | Natural-language text; must not be empty or whitespace. |
| `limit` | integer | no | Maximum results, default `10`. |
| `metadata` | object | no | Containment filter: only memories whose metadata contains this object (PostgreSQL JSONB `@>`). |

Example request:

```json
{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"memory_search","arguments":{"project_id":"memory-tool","query":"which port does the API use?","limit":5}}}
```

Example result. `text` holds a JSON array of records:

```json
{"jsonrpc":"2.0","id":4,"result":{"content":[{"type":"text","text":"[{\"content\":\"The API listens on port 8088.\",\"id\":\"6f1c1a52-6a59-4c2e-9d55-0c3c4f0b9a10\",\"metadata\":{\"source\":\"notes\"},\"project_id\":\"memory-tool\"}]"}],"isError":false}}
```

> [!NOTE]
> MCP tool results omit the `embedding` field (768 floats per record) to save agent context. The HTTP API still returns it.

### Errors

| Situation | MCP response |
|---|---|
| API rejects the input (e.g. empty `project_id` → HTTP 400) | `result.isError: true`, text `memory API returned 400: project_id must not be empty` |
| Ollama failure (HTTP 502) or database failure (HTTP 500) | `result.isError: true` with status and API message |
| API not reachable | `result.isError: true`, text `memory API request failed: ...` |
| Unknown tool or missing/invalid required arguments | JSON-RPC error `-32602` |
| Unknown method | JSON-RPC error `-32601` |
| Line is not valid JSON | JSON-RPC error `-32700`, `id: null` |

## 4. HTTP payloads

For direct HTTP use (the same calls `memory_mcp` makes), send `Content-Type: application/json`:

```http
POST /memory/store
{"project_id":"memory-tool","content":"The API listens on port 8088.","metadata":{"source":"notes"}}

→ 201 {"id":"…uuid…","project_id":"memory-tool","content":"The API listens on port 8088.","embedding":[…768 floats…],"metadata":{"source":"notes"}}
```

```http
POST /memory/search
{"project_id":"memory-tool","query":"which port does the API use?","limit":5,"metadata":{"source":"notes"}}

→ 200 [{"id":"…","project_id":"memory-tool","content":"…","embedding":[…],"metadata":{…}}]
```

| Status | Meaning | Body |
|---|---|---|
| 400 | Empty or whitespace `project_id`, `content`, or `query` | `{"error":"…"}` |
| 400 | Malformed JSON | plain text (Axum) |
| 415 | Missing or wrong `Content-Type` | plain text (Axum) |
| 422 | Missing required field or wrong type | plain text (Axum) |
| 500 | Database error | `{"error":"…"}` |
| 502 | Ollama error | `{"error":"…"}` |

## 5. Manual check

```powershell
'{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}',
'{"jsonrpc":"2.0","id":2,"method":"tools/list"}' |
  docker compose exec -T memory_api /app/target/debug/memory_mcp
```

Two JSON-RPC responses (ids 1 and 2) should be printed.

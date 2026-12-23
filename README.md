# memory-tool

[![CI](https://github.com/jacques234/memory-tool/actions/workflows/ci.yml/badge.svg)](https://github.com/jacques234/memory-tool/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/jacques234/memory-tool)](https://github.com/jacques234/memory-tool/releases/latest)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

**English** · [Español](README.es.md)

Local long-term memory for coding agents (Claude Code, Codex, Kiro). It is a single executable that speaks MCP over stdio, stores everything in SQLite and runs the embeddings and the re-ranking in its own process. No Docker, no servers, no Ollama.

The command-line messages and the instructions it installs for agents are currently in Spanish. Command names, arguments and the MCP tool descriptions are in English.

## Installation

Two commands:

```bash
# 1. Install the binary (Windows PowerShell)
powershell -ExecutionPolicy Bypass -c "irm https://github.com/jacques234/memory-tool/releases/latest/download/memory-tool-installer.ps1 | iex"
# Linux (x86_64)
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/jacques234/memory-tool/releases/latest/download/memory-tool-installer.sh | sh

# 2. Download the models and configure your agent
memory-tool setup claude-code    # or: codex, kiro
```

`setup` downloads the models once (about 432 MB) and then configures the agent. When it finishes, restart the agent so it loads the server, and check the result with `memory-tool doctor`.

**When upgrading from an earlier version:** before the first run of the new version, close every agent session (Claude Code, Codex, Kiro Crew) and back up `~/.memory-tool/memory.db` (and `memory.db-wal` / `memory.db-shm` if they exist). The database is migrated to a new format that earlier versions cannot read correctly.

**Windows requirement:** the binary uses the Visual C++ 2015-2022 runtime (x64). If you do not have it installed:

```powershell
winget install Microsoft.VCRedist.2015+.x64
```

**Linux requirement:** the binary needs glibc 2.39 or later and OpenSSL 3 (x86_64). Ubuntu 24.04, Debian 13 and Fedora 40 or later work; it does not start on Ubuntu 22.04 or Debian 12. The limit comes from the ONNX Runtime library that is linked into the executable.

**macOS:** no binary is published and the platform is not tested.

### Building from source

With `cargo` (Rust 1.88 or later):

```bash
cargo install --locked --git https://github.com/jacques234/memory-tool
memory-tool setup claude-code
```

- To install a specific version add `--tag v<version>`.
- On Windows you need the Visual Studio Build Tools with the "Desktop development with C++" workload (MSVC and the Windows SDK), plus the Visual C++ runtime above.
- On Linux you need a C and C++ compiler, `pkg-config` and the OpenSSL headers (`sudo apt install build-essential pkg-config libssl-dev` on Debian and Ubuntu). With a glibc older than 2.38 (for example Ubuntu 22.04) the build fails at link time with undefined symbols such as `__isoc23_strtol`.
- **Reinstalling on Windows:** while an agent has a session open, Windows locks `memory-tool.exe` (the agent keeps it running with `memory-tool mcp`), so `cargo install` and the installer fail to replace it. Close your Claude Code, Codex and Kiro sessions first.

## Supported agents

| Agent | What `setup` does |
|---|---|
| `claude-code` | If `claude` is on the `PATH`, runs `claude mcp add --scope user`. Otherwise merges `mcpServers.memory-tool` into `~/.claude.json`. It also adds the `hooks.SessionStart` hook to `~/.claude/settings.json` and the instructions block to `~/.claude/CLAUDE.md`. |
| `codex` | If `codex` is on the `PATH`, runs `codex mcp add`. Otherwise edits `~/.codex/config.toml`. It also adds `[[hooks.SessionStart]]` to `~/.codex/config.toml` and the instructions block to `~/.codex/AGENTS.md`. |
| `kiro` | Merges the entry into `~/.kiro/settings/mcp.json`, creates `~/.kiro/steering/memory-tool.md` only if it does not exist, and prints the steps to create the hook in the Crew panel. |

`setup` never deletes or overwrites other entries, saves `<file>.bak` with the original before changing it (only the first time, so the original is kept) and does not touch a file it cannot parse. It writes to a temporary file and renames it over the original, so the file is never left half-written. It also downloads the models if they are missing.

Claude Code rewrites `~/.claude.json` while it is open and can delete the entry that was just added. If `memory-tool doctor` does not show `agente claude-code: configurado` ("configured"), close Claude Code, run `memory-tool setup claude-code` again and reopen it.

### Context at session start

Besides the MCP server, `setup` installs two things per agent so that every session starts knowing what was already saved:

- **A start hook** that runs `memory-tool context` and hands the result to the agent as context.
- **Instructions** that tell it how to use the memory (search before working, what to save and with which `kind`, update instead of duplicating).

| Agent | Hook | Instructions |
|---|---|---|
| `claude-code` | `hooks.SessionStart` in `~/.claude/settings.json` (matcher `startup\|resume\|clear\|compact`), added without touching your other hooks. | Managed block in `~/.claude/CLAUDE.md`. |
| `codex` | `[[hooks.SessionStart]]` in `~/.codex/config.toml` (matcher `startup\|resume`). Codex asks you to approve it once with `/hooks`; until then it skips it. | Managed block in `~/.codex/AGENTS.md`. If you have an `AGENTS.override.md`, it takes priority over `AGENTS.md`. |
| `kiro` (Crew) | Not written: you have to create it in the Crew panel (Agent Capabilities → Hooks → `AgentSpawn` → command). `setup kiro` prints the exact steps. | `~/.kiro/steering/memory-tool.md`, only if it does not exist (if you already have one, it is left alone). |

The hook command is `memory-tool context` when the executable is on the `PATH`. Otherwise `setup` uses the quoted absolute path (with `/`) and warns you: that form may not work in PowerShell, so it is better to install the binary on the `PATH`.

The instruction blocks sit between `<!-- memory-tool:start -->` and `<!-- memory-tool:end -->`; running `setup` again replaces only what is inside. If those markers are malformed or duplicated, `setup` refuses to touch the file. `memory-tool doctor` reports `hook <agent>` and `instrucciones <agent>` ("instructions") as warnings, which never change the exit code.

## Commands

- `memory-tool mcp`: MCP server over stdio (the agent starts it). It never downloads models.
- `memory-tool setup <agent>`: downloads the models, configures the agent and installs the hook and the instructions.
- `memory-tool doctor [--download]`: checks the installation (data folder, database, FTS5, that the embedding model and the re-ranker load, agents, hooks and instructions, `project_id`). It creates the data folder and the database if they are missing, but only downloads models with `--download`. It exits with an error if something fails; a warning (for example, no agent configured) does not count as a failure.
- `memory-tool store "text" [--project P] [--metadata '{"k":"v"}'] [--kind K] [--force]`: saves a memory (see Kinds and Duplicates).
- `memory-tool search "query" [--project P] [--limit N] [--kind K]`: searches memories.
- `memory-tool list [--project P | --all] [--kind K] [--limit N]`: lists memories by update date, newest first (short id, date, kind, project with `--all`, and first line). By default, the current project and 20 results. It does not load the models.
- `memory-tool export <file> [--project P]`: exports to JSON (every project if you do not pass `--project`). It does not load the models.
- `memory-tool import <file>`: imports an exported file. It needs the models (it recomputes the embeddings) and never downloads them. It prints `importadas N, omitidas M` ("imported N, skipped M").
- `memory-tool context [--project P]`: prints the project's memories as session-start context (the hook uses it). It does not load the models and always exits with code 0: on any error it writes to stderr and leaves stdout empty.

MCP tools: `memory_store`, `memory_search`, `memory_update`, `memory_delete`.

### Kinds of memory

Every memory has a `kind` (`project` by default). A value outside this list is an error.

| kind | For |
|---|---|
| `project` | General project facts (structure, delivery status). |
| `decision` | Design or architecture decisions and their reason. |
| `gotcha` | Traps: odd errors, order that matters, missing variables. |
| `command` | Commands to build, test or run. |
| `preference` | The user's preferences for the project. |

Older databases (v1) are migrated automatically when opened; the `kind` comes from `metadata.type` if it is a valid value and is `project` otherwise. `memory_search` and `search` accept `kind` as a filter.

### Duplicates and updates

If you save something nearly identical (similarity >= 0.94, calibrated with the real models) to a memory of the same project, `memory_store` does not save it and answers `stored: false` with `duplicate_of` (id, kind, content and similarity) and a hint. If the fact changed, call `memory_update` with that id (it accepts `content`, `kind` and `metadata`, and keeps the `id` and the creation date). If it is something else, repeat the call with `force: true`. On the command line, `store` prints the hint and exits with code 0; `--force` saves anyway.

### Export and import

`export` writes a JSON file with `format: "memory-tool-export"`, `version: 1`, `exported_at` and the list of memories (`id`, `project_id`, `kind`, `content`, `metadata`, `created_at`, `updated_at`). It does not include embeddings, so it is portable across model versions. `import` validates the whole file before writing (a different `format`, a higher `version` or an invalid `kind` abort without importing anything), keeps ids, dates and kinds, and skips memories whose id already exists or that repeat the same project and content. It does not apply the semantic duplicate detection.

### Session-start context (`context`)

It prints a header and the project's memories by kind priority (`decision`, `preference`, `command`, `gotcha`, `project`) and, within each kind, from newest to oldest, up to a budget of 4000 characters; what does not fit is summarized in one line, `(+N memorias más: ...)` ("+N more memories"). The project comes from `--project`; otherwise from the `cwd` field of the JSON the hook receives on stdin; otherwise from `MEMORY_TOOL_PROJECT` or the current directory. If there is no database, project or memories, it prints nothing.

## Data

Everything lives in `~/.memory-tool/`: `memory.db` (SQLite) and `models/`. Set `MEMORY_TOOL_HOME` to use another folder.

## project_id

Every memory belongs to a project. It is resolved in this order: the explicit argument, then the `MEMORY_TOOL_PROJECT` variable, then the name of the folder that contains the `.git` closest to the current directory. If none applies, the tool returns an error asking for the `project_id`.

## Models and resources

Quantized to int8, with revisions pinned to a specific Hugging Face commit:

- Embeddings: `Xenova/multilingual-e5-small` (`onnx/model_quantized.onnx`), 384 dimensions.
- Re-ranker: `jinaai/jina-reranker-v2-base-multilingual` (`onnx/model_quantized.onnx`).

Total download: about 432 MB (once). Peak RAM during a search: about 1.1 GB. A `search` from the command line takes about 4 s because it loads the models; in `mcp` mode the models stay loaded and later searches are fast.

## Known limitation

Memories whose text contains a discarded-decision marker are hidden from the results unless the query also talks about discarding. The markers are Spanish phrases such as "descartamos", "se descartó" and "no usaremos" ("we discarded", "it was discarded", "we will not use"); the full list is in `src/services/ranking.rs`.

## Development

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
# With the models present (use MEMORY_TOOL_HOME to reuse the downloaded ones):
cargo test --release --test benchmark -- --ignored   # 8 RAG scenarios
cargo test --release -- --ignored   # includes the benchmark and the duplicate calibration
```

## Uninstalling

Close your agent sessions first (on Windows the binary is locked while it is in use).

1. Remove the `memory-tool` entry from each agent you configured:
   - **Claude Code:** `claude mcp remove memory-tool --scope user`. If you do not have the `claude` CLI, close Claude Code and delete the `"memory-tool"` key inside `"mcpServers"` in `~/.claude.json`.
   - **Codex:** `codex mcp remove memory-tool`, or delete the `[mcp_servers.memory-tool]` table from `~/.codex/config.toml`.
   - **Kiro:** delete the `"memory-tool"` key inside `"mcpServers"` in `~/.kiro/settings/mcp.json`.
2. Remove the session-start hook and the instructions:
   - **Claude Code:** in `~/.claude/settings.json`, delete from `hooks.SessionStart` the group whose command is `memory-tool context` or the absolute-path form `"<path>/memory-tool.exe" context` (leave the others). In `~/.claude/CLAUDE.md`, delete the block between `<!-- memory-tool:start -->` and `<!-- memory-tool:end -->`, markers included.
   - **Codex:** in `~/.codex/config.toml`, delete the `[[hooks.SessionStart]]` whose command is `memory-tool context` or the absolute-path form `"<path>/memory-tool.exe" context`. In `~/.codex/AGENTS.md`, delete the block between the same markers.
   - **Kiro Crew:** delete the `AgentSpawn` hook in the Crew panel (Agent Capabilities → Hooks) and, if you want, `~/.kiro/steering/memory-tool.md` (`setup` only creates it if it did not exist).
3. Delete the binary: `~/.cargo/bin/memory-tool` (`memory-tool.exe` on Windows), or `cargo uninstall memory-tool` if you installed it with `cargo`.
4. Delete the data folder `~/.memory-tool` (or the one in `MEMORY_TOOL_HOME`): it holds `memory.db` and the models.
5. If you had `HF_HOME` set, the models are in that Hugging Face cache and not in `~/.memory-tool/models`. Delete only its `models--Xenova--multilingual-e5-small`, `models--intfloat--multilingual-e5-small` and `models--jinaai--jina-reranker-v2-base-multilingual` folders; the rest may belong to other tools.
6. `setup` left a copy of the original of each agent file it edited directly: `~/.claude.json.bak`, `~/.claude/settings.json.bak`, `~/.claude/CLAUDE.md.bak`, `~/.codex/config.toml.bak`, `~/.codex/AGENTS.md.bak` or `~/.kiro/settings/mcp.json.bak`. Delete them when you no longer need them (do not restore them over the current files: they may be old).

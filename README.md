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

**Upgrading:** run the installer again (or `cargo install` again). You only need to repeat `setup` when a version changes the instructions for the agent, as 0.2.0 does (replacing with history, the trash and global memories): `setup` replaces only memory-tool's own block. Close your agent sessions first: on Windows the binary is locked while it is in use. When a new version changes the database format, its first run saves a copy of the old database as `~/.memory-tool/memory.db.v<N>.bak` (`N` is the old format number) and only then migrates `memory.db`; if the copy cannot be written, nothing is migrated. To go back to an older version, close the agents, install that version and put the copy back as `memory.db` (delete `memory.db-wal` and `memory.db-shm` if they exist). A version that finds a database newer than itself refuses to open it instead of misreading it. Versions up to 0.1.1 do neither: they make no copy and do not detect a newer database.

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
- `memory-tool uninstall [agent] [--delete-data]`: undoes `setup` for one agent, or for all of them if you do not name one. It keeps your memories and the models unless you pass `--delete-data` (see Uninstalling).
- `memory-tool doctor [--download]`: checks the installation (data folder, database, FTS5, that the embedding model and the re-ranker load, agents, hooks and instructions, `project_id`). It creates the data folder and the database if they are missing, but only downloads models with `--download`. It exits with an error if something fails; a warning (for example, no agent configured) does not count as a failure.
- `memory-tool store "text" [--project P | --global] [--metadata '{"k":"v"}'] [--kind K] [--force] [--supersedes ID] [--rejected]`: saves a memory (see Kinds, Life of a memory, Global memories and Duplicates).
- `memory-tool search "query" [--project P | --global] [--limit N] [--kind K] [--include-superseded]`: searches the active memories of the project and the global ones, and with `--include-superseded` also the ones that were replaced. `--global` searches only the global ones.
- `memory-tool list [--project P | --all | --global] [--kind K] [--limit N] [--status S]`: lists memories by update date, newest first (short id, date, kind, project with `--all`, and first line). By default, the active memories of the current project and 20 results; `--status superseded` lists the replaced ones and `--status deleted` the trash; `--global` lists the global memories instead of the project's. It does not load the models.
- `memory-tool restore <id>`: brings a memory back from the trash, or makes a replaced one active again. It does not load the models.
- `memory-tool purge`: empties the trash now instead of waiting 30 days. It does not load the models.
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

### Life of a memory

A memory is `active`, `superseded` or in the trash (`deleted`). Only active memories are searched, injected at session start and compared when looking for duplicates.

- **Replacing.** When a fact changes, store the new memory with `supersedes` set to the id of the old one (`--supersedes` on the command line). Both changes are written together: the old memory becomes `superseded`, points to the new one in `superseded_by` and is kept as history. `memory_search` with `include_superseded: true` (`--include-superseded`) also returns the replaced memories. `memory_update` is for fixing a memory without changing the fact: it overwrites the text and keeps no history.
- **Trash.** `memory_delete` sends a memory to the trash. It is erased 30 days later, the next time the MCP server starts or you run `store`, `search` or `import`, or right away with `memory-tool purge`. `memory_update` with `restore: true`, or `memory-tool restore <id>`, brings it back; the same call makes a superseded memory active again. `memory_delete` with `permanent: true` erases it at once: use it for something that should never have been stored, such as a secret.
- **Rejected alternatives.** A memory that records what was considered and turned down ("we evaluated Kafka and dropped it for cost") is still valid knowledge, so it is not a status: store it with `rejected: true` (`--rejected`). Search returns it labelled `rejected: true` and always after the accepted memories, so it does not pass for the answer to "what do we use?".

Wherever an id is asked for, its first 8 characters (the ones `list` and the session-start context show) are enough when they match a single memory.

A database written before these fields existed (schema v2) is migrated when it is opened, after a copy is saved as `memory.db.v2.bak`. Every memory becomes `active`, and the ones that search used to hide because all of their text carried a Spanish phrase such as "descartamos" or "se descartó" ("we discarded", "it was discarded") are flagged `rejected`, once. Fix a wrong flag with `memory_update` and `rejected: false`.

### Global memories

A memory belongs to one project, except the global ones, which apply to all of them. They are for what holds in any repository: your own preferences and conventions, or facts about your machine. A fact about one project stays in that project.

- **Storing.** `memory_store` with `scope: "global"` (`--global` on the command line). No `project_id` is needed.
- **Searching.** Every project search also searches the global memories, in the same ranking, and returns them labelled `scope: "global"`. `memory_search` with `scope: "global"` (`search --global`) searches only those.
- **Promoting.** `memory_update` with `scope: "global"` moves a project memory out of its project and keeps its id and dates. There is no way back: delete it and store it in the project.
- **Replacing.** A global memory is replaced by another global one: store with `supersedes` and `scope: "global"`.

They are stored under the reserved project id `@global`, which is what `list --all` and the exported files show; `list --global` lists only them.

### Duplicates and updates

If you save something nearly identical (similarity >= 0.94, calibrated with the real models) to an active memory of the same project or to a global one, `memory_store` does not save it and answers `stored: false` with `duplicate_of` (id, kind, content and similarity) and a hint. If the fact changed, store it again with `supersedes` set to that id. If you are only fixing the text, call `memory_update` with that id (it accepts `content`, `kind`, `metadata`, `rejected` and `restore`, and keeps the `id` and the creation date). If it is something else, repeat the call with `force: true`. On the command line, `store` prints the hint and exits with code 0; `--force` saves anyway.

### Export and import

`export` writes a JSON file with `format: "memory-tool-export"`, `version: 2`, `exported_at` and the list of memories (`id`, `project_id`, `kind`, `content`, `metadata`, `created_at`, `updated_at`, `status`, and `superseded_by` and `rejected` when they apply). It holds the active memories and the ones they replaced, not the trash. It does not include embeddings, so it is portable across model versions. `import` validates the whole file before writing (a different `format`, a higher `version` or an invalid `kind` abort without importing anything), keeps ids, dates, kinds and statuses, and skips memories whose id already exists or that repeat the same project and content. It does not apply the semantic duplicate detection. Files with `version: 1` are still accepted; their memories come in as active.

### Session-start context (`context`)

It prints a header, then the global memories in a section of their own (at most 1000 characters, so that they never crowd out the project), then the project's active memories by kind priority (`decision`, `preference`, `command`, `gotcha`, `project`) and, within each kind, from newest to oldest with the rejected alternatives last and marked `(rechazada)` ("rejected"), up to a budget of 4000 characters; what does not fit is summarized in one line, `(+N memorias más: ...)` ("+N more memories"). The project comes from `--project`; otherwise from the `cwd` field of the JSON the hook receives on stdin; otherwise from `MEMORY_TOOL_PROJECT` or the current directory. If there is no database, project or memories, it prints nothing.

## Data

Everything lives in `~/.memory-tool/`: `memory.db` (SQLite) and `models/`. Set `MEMORY_TOOL_HOME` to use another folder.

## project_id

Every memory belongs to a project, or to the reserved `@global` one (see Global memories). The project is resolved in this order: the explicit argument, then the `MEMORY_TOOL_PROJECT` variable, then the name of the folder that contains the `.git` closest to the current directory. If none applies, the tool returns an error asking for the `project_id`.

## Models and resources

Quantized to int8, with revisions pinned to a specific Hugging Face commit:

- Embeddings: `Xenova/multilingual-e5-small` (`onnx/model_quantized.onnx`), 384 dimensions.
- Re-ranker: `jinaai/jina-reranker-v2-base-multilingual` (`onnx/model_quantized.onnx`).

Total download: about 432 MB (once). Peak RAM during a search: about 1.1 GB. A `search` from the command line takes about 4 s because it loads the models; in `mcp` mode the models stay loaded and later searches are fast.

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

```bash
memory-tool uninstall                # every agent; keeps your memories and the models
memory-tool uninstall codex          # only one agent: claude-code, codex or kiro
memory-tool uninstall --delete-data  # every agent, and also deletes the memories and the models
```

`uninstall` undoes what `setup` did, with the same guarantees: it does not touch other entries, saves `<file>.bak` the first time it changes a file, writes to a temporary file and renames it over the original, and refuses a file it cannot parse. In that case it leaves the file as it is, carries on with the rest and exits with an error. Running it again is safe: what is already gone is reported as not present.

| Agent | What `uninstall` removes |
|---|---|
| `claude-code` | The `memory-tool` server (with `claude mcp remove memory-tool --scope user` if `claude` is on the `PATH`, otherwise from `mcpServers` in `~/.claude.json`), its hooks in `hooks.SessionStart` of `~/.claude/settings.json`, and the instructions block in `~/.claude/CLAUDE.md`. |
| `codex` | The server (with `codex mcp remove memory-tool` if `codex` is on the `PATH`, otherwise `[mcp_servers.memory-tool]` in `~/.codex/config.toml`), its `[[hooks.SessionStart]]` hooks in `~/.codex/config.toml`, and the instructions block in `~/.codex/AGENTS.md`. |
| `kiro` | The entry in `~/.kiro/settings/mcp.json`, and `~/.kiro/steering/memory-tool.md` only if it is still exactly what `setup` wrote (if you edited it, it is left alone). The Crew hook cannot be removed from outside: delete the `AgentSpawn` hook in the Crew panel (Agent Capabilities → Hooks). |

Only memory-tool's own hooks are removed, whether the command is `memory-tool context` or the absolute-path form; a hook group that is left empty goes with them. If `CLAUDE.md` or `AGENTS.md` held nothing but the instructions block, the file is deleted. If the block markers are malformed or duplicated, the file is not touched.

**Your data is kept unless you ask.** `uninstall` never deletes memories or models by default. With `--delete-data` it deletes `memory.db` (with `memory.db-wal`, `memory.db-shm` and the `memory.db.v<N>.bak` copies) and the `models` folder from `~/.memory-tool` (or from `MEMORY_TOOL_HOME`), and then the folder itself if nothing else is left in it. The flag only works for a full uninstall, not together with an agent. To keep a copy of your memories first, run `memory-tool export memories.json`.

What is left for you:

1. Delete the binary. `uninstall` prints its path, because a running program cannot delete itself on Windows: `~/.cargo/bin/memory-tool` (`memory-tool.exe` on Windows), or `cargo uninstall memory-tool` if you installed it with `cargo`.
2. If you had `HF_HOME` set, the models are in that Hugging Face cache and not in `~/.memory-tool/models`, and `--delete-data` does not touch them. Delete only its `models--Xenova--multilingual-e5-small`, `models--intfloat--multilingual-e5-small` and `models--jinaai--jina-reranker-v2-base-multilingual` folders; the rest may belong to other tools.
3. `setup` and `uninstall` left a copy of the original of each agent file they edited directly: `~/.claude.json.bak`, `~/.claude/settings.json.bak`, `~/.claude/CLAUDE.md.bak`, `~/.codex/config.toml.bak`, `~/.codex/AGENTS.md.bak` or `~/.kiro/settings/mcp.json.bak`. Delete them when you no longer need them (do not restore them over the current files: they may be old).

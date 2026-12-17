# memory-tool

Memoria local de largo plazo para agentes de código (Claude Code, Codex, Kiro). Es un único ejecutable que habla MCP por stdio, guarda en SQLite y ejecuta los embeddings y el re-ranking en el propio proceso. Sin Docker, sin servidores, sin Ollama.

## Instalación

Dos comandos:

```bash
# 1. Instalar el binario (Windows PowerShell)
powershell -ExecutionPolicy Bypass -c "irm https://github.com/jacques234/memory-tool/releases/latest/download/memory-tool-installer.ps1 | iex"
# macOS / Linux
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/jacques234/memory-tool/releases/latest/download/memory-tool-installer.sh | sh

# 2. Descargar los modelos y configurar tu agente
memory-tool setup claude-code    # o: codex, kiro
```

El instalador requiere una release publicada y el repositorio público. Mientras tanto:

```bash
cargo install --git https://github.com/jacques234/memory-tool
memory-tool setup claude-code
```

Requiere Rust 1.88 o superior.

## Agentes soportados

| Agente | Qué hace `setup` |
|---|---|
| `claude-code` | Si `claude` está en el `PATH`, ejecuta `claude mcp add --scope user`. Si no, fusiona `mcpServers.memory-tool` en `~/.claude.json`. |
| `codex` | Si `codex` está en el `PATH`, ejecuta `codex mcp add`. Si no, edita `~/.codex/config.toml`. |
| `kiro` | Fusiona la entrada en `~/.kiro/settings/mcp.json`. |

`setup` nunca borra ni pisa otras entradas, guarda `<archivo>.bak` del original antes de modificarlo y no toca un archivo que no se puede interpretar. También descarga los modelos si faltan.

## Comandos

- `memory-tool mcp`: servidor MCP por stdio (lo lanza el agente). Nunca descarga modelos.
- `memory-tool setup <agente>`: descarga modelos y configura el agente.
- `memory-tool doctor [--download]`: comprueba la instalación (carpeta de datos, base de datos, FTS5, modelos, agentes, `project_id`).
- `memory-tool store "texto" [--project P] [--metadata '{"k":"v"}']`: guarda una memoria.
- `memory-tool search "consulta" [--project P] [--limit N]`: busca memorias.

Herramientas MCP: `memory_store`, `memory_search`, `memory_delete`.

## Datos

Todo vive en `~/.memory-tool/`: `memory.db` (SQLite) y `models/`. Define `MEMORY_TOOL_HOME` para usar otra carpeta.

## project_id

Cada memoria pertenece a un proyecto. Se resuelve así: argumento explícito, luego la variable `MEMORY_TOOL_PROJECT`, luego el nombre de la carpeta que contiene el `.git` más cercano al directorio actual. Si nada aplica, la herramienta devuelve un error pidiendo el `project_id`.

## Modelos y recursos

Cuantizados a int8, con revisiones fijadas a un commit concreto de Hugging Face:

- Embeddings: `Xenova/multilingual-e5-small` (`onnx/model_quantized.onnx`), 384 dimensiones.
- Re-ranker: `jinaai/jina-reranker-v2-base-multilingual` (`onnx/model_quantized.onnx`).

Descarga total: unos 432 MB (una sola vez). Pico de RAM durante una búsqueda: unos 1,1 GB. Un `search` desde la CLI tarda unos 4 s porque carga los modelos; en modo `mcp` los modelos quedan cargados y las búsquedas siguientes son rápidas.

## Limitación conocida

Las memorias cuyo texto contiene un marcador de decisión descartada (por ejemplo "descartamos", "se descartó", "no usaremos"; lista completa en `src/services/ranking.rs`) se ocultan de los resultados salvo que la consulta también hable de descartar.

## Desarrollo

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
# Con los modelos presentes (usa MEMORY_TOOL_HOME para reutilizar los descargados):
cargo test --release --test benchmark -- --ignored   # 8 escenarios RAG
cargo test --release -- --ignored
```

## Desinstalar

Borra el binario (`~/.cargo/bin/memory-tool`) y la carpeta `~/.memory-tool`. Elimina también la entrada `memory-tool` de la configuración de tu agente (`claude mcp remove memory-tool`, `codex mcp remove memory-tool` o el archivo de Kiro).

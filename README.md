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

`setup` descarga los modelos una sola vez (unos 432 MB) y después configura el agente. Al terminar, reinicia el agente para que cargue el servidor y compruébalo con `memory-tool doctor`.

**Requisito en Windows:** el binario usa el runtime de Visual C++ 2015-2022 (x64). Si no lo tienes instalado:

```powershell
winget install Microsoft.VCRedist.2015+.x64
```

### Compilar desde el código fuente

El instalador requiere una release publicada y el repositorio público. Mientras tanto se compila con `cargo` (Rust 1.88 o superior):

```bash
cargo install --locked --git https://github.com/jacques234/memory-tool --branch feature/slice-9-binario-local
memory-tool setup claude-code
```

- `cargo install --git` sin `--branch` instala la rama por defecto, que hasta fusionar esta rama sigue siendo la versión antigua con Docker. Cuando se fusione, quita `--branch ...`.
- En Windows hacen falta las Build Tools de Visual Studio con la carga de trabajo "Desarrollo para el escritorio con C++" (MSVC y Windows SDK), además del runtime de Visual C++ de arriba.
- Si el repositorio es privado, `cargo` necesita tus credenciales de git. La forma más simple es que use tu `git` (con su gestor de credenciales):

  ```bash
  # bash
  CARGO_NET_GIT_FETCH_WITH_CLI=true cargo install --locked --git ...
  # PowerShell
  $env:CARGO_NET_GIT_FETCH_WITH_CLI = "true"; cargo install --locked --git ...
  ```

- **Reinstalar en Windows:** mientras un agente tiene una sesión abierta, Windows bloquea `memory-tool.exe` (el agente lo mantiene en marcha con `memory-tool mcp`) y `cargo install` o el instalador fallan al reemplazarlo. Cierra antes las sesiones de Claude Code, Codex y Kiro.

## Agentes soportados

| Agente | Qué hace `setup` |
|---|---|
| `claude-code` | Si `claude` está en el `PATH`, ejecuta `claude mcp add --scope user`. Si no, fusiona `mcpServers.memory-tool` en `~/.claude.json`. |
| `codex` | Si `codex` está en el `PATH`, ejecuta `codex mcp add`. Si no, edita `~/.codex/config.toml`. |
| `kiro` | Fusiona la entrada en `~/.kiro/settings/mcp.json`. |

`setup` nunca borra ni pisa otras entradas, guarda `<archivo>.bak` del original antes de modificarlo (solo la primera vez, para conservar el original) y no toca un archivo que no se puede interpretar. Escribe en un temporal y lo renombra sobre el original, así que el archivo nunca queda a medias. También descarga los modelos si faltan.

Claude Code reescribe `~/.claude.json` mientras está abierto y puede borrar la entrada recién añadida. Si `memory-tool doctor` no muestra `agente claude-code: configurado`, cierra Claude Code, vuelve a ejecutar `memory-tool setup claude-code` y ábrelo de nuevo.

## Comandos

- `memory-tool mcp`: servidor MCP por stdio (lo lanza el agente). Nunca descarga modelos.
- `memory-tool setup <agente>`: descarga modelos y configura el agente.
- `memory-tool doctor [--download]`: comprueba la instalación (carpeta de datos, base de datos, FTS5, que el modelo de embeddings y el re-ranker cargan, agentes, `project_id`). Crea la carpeta de datos y la base de datos si faltan, pero solo descarga modelos con `--download`. Sale con error si algo falla; un aviso (por ejemplo, ningún agente configurado) no cuenta como fallo.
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

Cierra antes las sesiones de los agentes (en Windows el binario está bloqueado mientras se usa).

1. Quita la entrada `memory-tool` de cada agente que configuraste:
   - **Claude Code:** `claude mcp remove memory-tool --scope user`. Si no tienes la CLI `claude`, con Claude Code cerrado borra la clave `"memory-tool"` dentro de `"mcpServers"` en `~/.claude.json`.
   - **Codex:** `codex mcp remove memory-tool`, o borra la tabla `[mcp_servers.memory-tool]` de `~/.codex/config.toml`.
   - **Kiro:** borra la clave `"memory-tool"` dentro de `"mcpServers"` en `~/.kiro/settings/mcp.json`.
2. Borra el binario: `~/.cargo/bin/memory-tool` (`memory-tool.exe` en Windows), o `cargo uninstall memory-tool` si lo instalaste con `cargo`.
3. Borra la carpeta de datos `~/.memory-tool` (o la de `MEMORY_TOOL_HOME`): contiene `memory.db` y los modelos.
4. Si tenías definida `HF_HOME`, los modelos están en esa caché de Hugging Face y no en `~/.memory-tool/models`. Borra solo sus carpetas `models--Xenova--multilingual-e5-small`, `models--intfloat--multilingual-e5-small` y `models--jinaai--jina-reranker-v2-base-multilingual`; el resto puede ser de otras herramientas.
5. `setup` dejó una copia del archivo original de cada agente que editó directamente: `~/.claude.json.bak`, `~/.codex/config.toml.bak` o `~/.kiro/settings/mcp.json.bak`. Bórralas cuando ya no las necesites (no las restaures encima: pueden ser antiguas).

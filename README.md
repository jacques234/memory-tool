# memory-tool

Memoria local de largo plazo para agentes de código (Claude Code, Codex, Kiro). Es un único ejecutable que habla MCP por stdio, guarda en SQLite y ejecuta los embeddings y el re-ranking en el propio proceso. Sin Docker, sin servidores, sin Ollama.

## Instalación

> **El repositorio es privado.** Los instaladores de una línea de abajo descargan sin credenciales, así que solo funcionan si el repositorio es público. Mientras sea privado, instala de una de estas formas:
>
> - **Binario de la release:** con tu sesión de GitHub abierta en el navegador, descarga desde la página de *Releases* el archivo de tu plataforma (`memory-tool-x86_64-pc-windows-msvc.zip`, `memory-tool-x86_64-unknown-linux-gnu.tar.xz` o `memory-tool-aarch64-apple-darwin.tar.xz`), descomprímelo y copia `memory-tool` (o `memory-tool.exe`) a una carpeta de tu `PATH`, por ejemplo `~/.cargo/bin`.
> - **Desde el código fuente:** ver [Compilar desde el código fuente](#compilar-desde-el-código-fuente).
>
> Después sigue con el paso 2 (`memory-tool setup ...`).

Dos comandos (repositorio público):

```bash
# 1. Instalar el binario (Windows PowerShell)
powershell -ExecutionPolicy Bypass -c "irm https://github.com/jacques234/memory-tool/releases/latest/download/memory-tool-installer.ps1 | iex"
# macOS / Linux
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/jacques234/memory-tool/releases/latest/download/memory-tool-installer.sh | sh

# 2. Descargar los modelos y configurar tu agente
memory-tool setup claude-code    # o: codex, kiro
```

`setup` descarga los modelos una sola vez (unos 432 MB) y después configura el agente. Al terminar, reinicia el agente para que cargue el servidor y compruébalo con `memory-tool doctor`.

**Al actualizar desde una versión anterior:** antes de la primera ejecución de la versión nueva, cierra todas las sesiones de agentes (Claude Code, Codex, Kiro Crew) y copia `~/.memory-tool/memory.db` (y `memory.db-wal` / `memory.db-shm` si existen) como copia de seguridad. La base de datos se migra a un formato nuevo que las versiones anteriores no pueden leer correctamente.

**Requisito en Windows:** el binario usa el runtime de Visual C++ 2015-2022 (x64). Si no lo tienes instalado:

```powershell
winget install Microsoft.VCRedist.2015+.x64
```

### Compilar desde el código fuente

Con `cargo` (Rust 1.88 o superior):

```bash
cargo install --locked --git https://github.com/jacques234/memory-tool
memory-tool setup claude-code
```

- Para instalar una versión concreta añade `--tag v<versión>`.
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
| `claude-code` | Si `claude` está en el `PATH`, ejecuta `claude mcp add --scope user`. Si no, fusiona `mcpServers.memory-tool` en `~/.claude.json`. Además añade el hook `hooks.SessionStart` en `~/.claude/settings.json` y el bloque de instrucciones en `~/.claude/CLAUDE.md`. |
| `codex` | Si `codex` está en el `PATH`, ejecuta `codex mcp add`. Si no, edita `~/.codex/config.toml`. Además añade `[[hooks.SessionStart]]` en `~/.codex/config.toml` y el bloque de instrucciones en `~/.codex/AGENTS.md`. |
| `kiro` | Fusiona la entrada en `~/.kiro/settings/mcp.json`, crea `~/.kiro/steering/memory-tool.md` solo si no existe e imprime los pasos para crear el hook en el panel de Crew. |

`setup` nunca borra ni pisa otras entradas, guarda `<archivo>.bak` del original antes de modificarlo (solo la primera vez, para conservar el original) y no toca un archivo que no se puede interpretar. Escribe en un temporal y lo renombra sobre el original, así que el archivo nunca queda a medias. También descarga los modelos si faltan.

Claude Code reescribe `~/.claude.json` mientras está abierto y puede borrar la entrada recién añadida. Si `memory-tool doctor` no muestra `agente claude-code: configurado`, cierra Claude Code, vuelve a ejecutar `memory-tool setup claude-code` y ábrelo de nuevo.

### Contexto al inicio de sesión

Además del servidor MCP, `setup` instala dos cosas por agente para que cada sesión arranque sabiendo lo que ya se guardó:

- **Hook de inicio** que ejecuta `memory-tool context` y entrega el resultado al agente como contexto.
- **Instrucciones** que le dicen cómo usar la memoria (buscar antes de trabajar, qué guardar y con qué `kind`, actualizar en vez de duplicar).

| Agente | Hook | Instrucciones |
|---|---|---|
| `claude-code` | `hooks.SessionStart` en `~/.claude/settings.json` (matcher `startup\|resume\|clear\|compact`), añadido sin tocar tus otros hooks. | Bloque gestionado en `~/.claude/CLAUDE.md`. |
| `codex` | `[[hooks.SessionStart]]` en `~/.codex/config.toml` (matcher `startup\|resume`). Codex pide aprobarlo una vez con `/hooks`; hasta entonces lo omite. | Bloque gestionado en `~/.codex/AGENTS.md`. Si tienes un `AGENTS.override.md`, tiene prioridad sobre `AGENTS.md`. |
| `kiro` (Crew) | No se escribe: hay que crearlo en el panel de Crew (Agent Capabilities → Hooks → `AgentSpawn` → comando). `setup kiro` imprime los pasos exactos. | `~/.kiro/steering/memory-tool.md`, solo si no existe (si ya lo tienes, no se toca). |

El comando del hook es `memory-tool context` cuando el ejecutable está en el `PATH`. Si no, `setup` usa la ruta absoluta entre comillas (con `/`) y avisa: en PowerShell puede no funcionar, así que conviene instalarlo en el `PATH`.

Los bloques de instrucciones van entre `<!-- memory-tool:start -->` y `<!-- memory-tool:end -->`; repetir `setup` reemplaza solo lo de dentro. Si esos marcadores están mal formados o duplicados, `setup` se niega a tocar el archivo. `memory-tool doctor` informa de `hook <agente>` e `instrucciones <agente>` como avisos (nunca cambian el código de salida).

## Comandos

- `memory-tool mcp`: servidor MCP por stdio (lo lanza el agente). Nunca descarga modelos.
- `memory-tool setup <agente>`: descarga modelos, configura el agente e instala el hook y las instrucciones.
- `memory-tool doctor [--download]`: comprueba la instalación (carpeta de datos, base de datos, FTS5, que el modelo de embeddings y el re-ranker cargan, agentes, hooks e instrucciones, `project_id`). Crea la carpeta de datos y la base de datos si faltan, pero solo descarga modelos con `--download`. Sale con error si algo falla; un aviso (por ejemplo, ningún agente configurado) no cuenta como fallo.
- `memory-tool store "texto" [--project P] [--metadata '{"k":"v"}'] [--kind K] [--force]`: guarda una memoria (ver Tipos y Duplicados).
- `memory-tool search "consulta" [--project P] [--limit N] [--kind K]`: busca memorias.
- `memory-tool list [--project P | --all] [--kind K] [--limit N]`: lista memorias por fecha de actualización descendente (id corto, fecha, tipo, proyecto con `--all` y primera línea). Por defecto, el proyecto actual y 20 resultados. No carga modelos.
- `memory-tool export <archivo> [--project P]`: exporta a JSON (todos los proyectos si no pasas `--project`). No carga modelos.
- `memory-tool import <archivo>`: importa un archivo exportado. Necesita los modelos (recalcula los embeddings) y nunca los descarga. Imprime `importadas N, omitidas M`.
- `memory-tool context [--project P]`: imprime las memorias del proyecto como contexto de inicio de sesión (lo usa el hook). No carga modelos y siempre sale con código 0: ante cualquier error escribe a stderr y deja stdout vacío.

Herramientas MCP: `memory_store`, `memory_search`, `memory_update`, `memory_delete`.

### Tipos de memoria

Cada memoria tiene un `kind` (por defecto `project`). Un valor fuera de la lista es un error.

| kind | Para |
|---|---|
| `project` | Hechos generales del proyecto (estructura, estado de una entrega). |
| `decision` | Decisiones de diseño o arquitectura y su motivo. |
| `gotcha` | Trampas: errores raros, órdenes que importan, variables que faltan. |
| `command` | Comandos para compilar, probar o levantar. |
| `preference` | Preferencias del usuario sobre el proyecto. |

Las bases de datos anteriores (v1) se migran solas al abrirlas; el `kind` sale de `metadata.type` si es un valor válido y, si no, es `project`. `memory_search` y `search` aceptan `kind` para filtrar.

### Duplicados y actualización

Si guardas algo casi idéntico (similitud >= 0,94, calibrada con los modelos reales) a una memoria del mismo proyecto, `memory_store` no guarda y responde `stored: false` con `duplicate_of` (id, tipo, contenido y similitud) y un aviso. Si el hecho cambió, llama a `memory_update` con ese id (acepta `content`, `kind` y `metadata`; conserva `id` y fecha de creación). Si es otra cosa, repite con `force: true`. En la CLI, `store` imprime el aviso y sale con código 0; `--force` guarda igualmente.

### Exportar e importar

`export` escribe un JSON con `format: "memory-tool-export"`, `version: 1`, `exported_at` y la lista de memorias (`id`, `project_id`, `kind`, `content`, `metadata`, `created_at`, `updated_at`). No incluye embeddings, así que es portable entre versiones de modelo. `import` valida todo el archivo antes de escribir (otro `format`, una `version` mayor o un `kind` inválido abortan sin importar nada), conserva ids, fechas y tipos, y omite las memorias cuyo id ya existe o que repiten el mismo proyecto y contenido. No aplica la detección de duplicados semántica.

### Contexto de inicio (`context`)

Imprime un encabezado y las memorias del proyecto por prioridad de tipo (`decision`, `preference`, `command`, `gotcha`, `project`) y, dentro de cada tipo, de más reciente a más antigua, hasta un presupuesto de 4000 caracteres; lo que no cabe se resume en una línea `(+N memorias más: ...)`. El proyecto sale de `--project`; si no, del campo `cwd` del JSON que el hook recibe por stdin; si no, de `MEMORY_TOOL_PROJECT` o del directorio actual. Si no hay base de datos, proyecto o memorias, no imprime nada.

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
cargo test --release -- --ignored   # incluye el benchmark y la calibración de duplicados
```

## Desinstalar

Cierra antes las sesiones de los agentes (en Windows el binario está bloqueado mientras se usa).

1. Quita la entrada `memory-tool` de cada agente que configuraste:
   - **Claude Code:** `claude mcp remove memory-tool --scope user`. Si no tienes la CLI `claude`, con Claude Code cerrado borra la clave `"memory-tool"` dentro de `"mcpServers"` en `~/.claude.json`.
   - **Codex:** `codex mcp remove memory-tool`, o borra la tabla `[mcp_servers.memory-tool]` de `~/.codex/config.toml`.
   - **Kiro:** borra la clave `"memory-tool"` dentro de `"mcpServers"` en `~/.kiro/settings/mcp.json`.
2. Quita el hook y las instrucciones de inicio de sesión:
   - **Claude Code:** en `~/.claude/settings.json`, borra de `hooks.SessionStart` el grupo cuyo comando es `memory-tool context` o la forma con ruta absoluta `"<ruta>/memory-tool.exe" context` (deja los demás). En `~/.claude/CLAUDE.md`, borra el bloque entre `<!-- memory-tool:start -->` y `<!-- memory-tool:end -->`, marcadores incluidos.
   - **Codex:** en `~/.codex/config.toml`, borra el `[[hooks.SessionStart]]` cuyo comando es `memory-tool context` o la forma con ruta absoluta `"<ruta>/memory-tool.exe" context`. En `~/.codex/AGENTS.md`, borra el bloque entre los mismos marcadores.
   - **Kiro Crew:** borra el hook `AgentSpawn` en el panel de Crew (Agent Capabilities → Hooks) y, si quieres, `~/.kiro/steering/memory-tool.md` (`setup` solo lo crea si no existía).
3. Borra el binario: `~/.cargo/bin/memory-tool` (`memory-tool.exe` en Windows), o `cargo uninstall memory-tool` si lo instalaste con `cargo`.
4. Borra la carpeta de datos `~/.memory-tool` (o la de `MEMORY_TOOL_HOME`): contiene `memory.db` y los modelos.
5. Si tenías definida `HF_HOME`, los modelos están en esa caché de Hugging Face y no en `~/.memory-tool/models`. Borra solo sus carpetas `models--Xenova--multilingual-e5-small`, `models--intfloat--multilingual-e5-small` y `models--jinaai--jina-reranker-v2-base-multilingual`; el resto puede ser de otras herramientas.
6. `setup` dejó una copia del archivo original de cada agente que editó directamente: `~/.claude.json.bak`, `~/.claude/settings.json.bak`, `~/.claude/CLAUDE.md.bak`, `~/.codex/config.toml.bak`, `~/.codex/AGENTS.md.bak` o `~/.kiro/settings/mcp.json.bak`. Bórralas cuando ya no las necesites (no las restaures encima: pueden ser antiguas).

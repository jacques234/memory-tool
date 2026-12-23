# memory-tool

[English](README.md) · **Español**

Memoria local de largo plazo para agentes de código (Claude Code, Codex, Kiro). Es un único ejecutable que habla MCP por stdio, guarda en SQLite y ejecuta los embeddings y el re-ranking en el propio proceso. Sin Docker, sin servidores, sin Ollama.

## Instalación

Dos comandos:

```bash
# 1. Instalar el binario (Windows PowerShell)
powershell -ExecutionPolicy Bypass -c "irm https://github.com/jacques234/memory-tool/releases/latest/download/memory-tool-installer.ps1 | iex"
# Linux (x86_64)
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/jacques234/memory-tool/releases/latest/download/memory-tool-installer.sh | sh

# 2. Descargar los modelos y configurar tu agente
memory-tool setup claude-code    # o: codex, kiro
```

`setup` descarga los modelos una sola vez (unos 432 MB) y después configura el agente. Al terminar, reinicia el agente para que cargue el servidor y compruébalo con `memory-tool doctor`.

**Actualizar:** vuelve a ejecutar el instalador (o `cargo install`). Solo hace falta repetir `setup` cuando una versión cambia las instrucciones del agente, como la 0.2.0 (reemplazo con historial, papelera y memorias globales): `setup` reemplaza solo el bloque de memory-tool. Cierra antes las sesiones de los agentes: en Windows el binario queda bloqueado mientras está en uso. Cuando una versión nueva cambia el formato de la base de datos, su primera ejecución guarda una copia de la base anterior en `~/.memory-tool/memory.db.v<N>.bak` (`N` es el número del formato anterior) y solo entonces migra `memory.db`; si la copia no se puede escribir, no se migra nada. Para volver a una versión anterior, cierra los agentes, instala esa versión y pon la copia de nuevo como `memory.db` (borra `memory.db-wal` y `memory.db-shm` si existen). Una versión que encuentra una base de datos más nueva que ella se niega a abrirla en vez de leerla mal. Las versiones hasta la 0.1.1 no hacen ninguna de las dos cosas: no guardan copia ni detectan una base más nueva.

**Requisito en Windows:** el binario usa el runtime de Visual C++ 2015-2022 (x64). Si no lo tienes instalado:

```powershell
winget install Microsoft.VCRedist.2015+.x64
```

**Requisito en Linux:** el binario necesita glibc 2.39 o superior y OpenSSL 3 (x86_64). Sirven Ubuntu 24.04, Debian 13 y Fedora 40 o posteriores; en Ubuntu 22.04 o Debian 12 no arranca. El límite lo pone la librería de ONNX Runtime que se enlaza dentro del ejecutable.

**macOS:** no hay binario publicado ni se prueba en esa plataforma.

### Compilar desde el código fuente

Con `cargo` (Rust 1.88 o superior):

```bash
cargo install --locked --git https://github.com/jacques234/memory-tool
memory-tool setup claude-code
```

- Para instalar una versión concreta añade `--tag v<versión>`.
- En Windows hacen falta las Build Tools de Visual Studio con la carga de trabajo "Desarrollo para el escritorio con C++" (MSVC y Windows SDK), además del runtime de Visual C++ de arriba.
- En Linux hacen falta un compilador de C y C++, `pkg-config` y las cabeceras de OpenSSL (`sudo apt install build-essential pkg-config libssl-dev` en Debian y Ubuntu). Con una glibc anterior a la 2.38 (por ejemplo Ubuntu 22.04) la compilación falla al enlazar con símbolos sin definir como `__isoc23_strtol`.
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
- `memory-tool uninstall [agente] [--delete-data]`: deshace `setup` en un agente, o en todos si no indicas ninguno. Conserva tus memorias y los modelos salvo que pases `--delete-data` (ver Desinstalar).
- `memory-tool doctor [--download]`: comprueba la instalación (carpeta de datos, base de datos, FTS5, que el modelo de embeddings y el re-ranker cargan, agentes, hooks e instrucciones, `project_id`). Crea la carpeta de datos y la base de datos si faltan, pero solo descarga modelos con `--download`. Sale con error si algo falla; un aviso (por ejemplo, ningún agente configurado) no cuenta como fallo.
- `memory-tool store "texto" [--project P | --global] [--metadata '{"k":"v"}'] [--kind K] [--force] [--supersedes ID] [--rejected]`: guarda una memoria (ver Tipos, Vida de una memoria, Memorias globales y Duplicados).
- `memory-tool search "consulta" [--project P | --global] [--limit N] [--kind K] [--include-superseded]`: busca en las memorias vigentes del proyecto y en las globales y, con `--include-superseded`, también en las reemplazadas. `--global` busca solo en las globales.
- `memory-tool list [--project P | --all | --global] [--kind K] [--limit N] [--status S]`: lista memorias por fecha de actualización descendente (id corto, fecha, tipo, proyecto con `--all` y primera línea). Por defecto, las memorias vigentes del proyecto actual y 20 resultados; `--status superseded` lista las reemplazadas y `--status deleted` la papelera; `--global` lista las memorias globales en vez de las del proyecto. No carga modelos.
- `memory-tool restore <id>`: recupera una memoria de la papelera o vuelve vigente una reemplazada. No carga modelos.
- `memory-tool purge`: vacía la papelera ahora en vez de esperar 30 días. No carga modelos.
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

### Vida de una memoria

Una memoria está `active` (vigente), `superseded` (reemplazada) o en la papelera (`deleted`). Solo las vigentes se buscan, se inyectan al inicio de sesión y se comparan al detectar duplicados.

- **Reemplazar.** Cuando un hecho cambia, guarda la memoria nueva con `supersedes` y el id de la anterior (`--supersedes` en la CLI). Los dos cambios se escriben juntos: la anterior pasa a `superseded`, apunta a la nueva en `superseded_by` y se conserva como historial. `memory_search` con `include_superseded: true` (`--include-superseded`) devuelve también las reemplazadas. `memory_update` sirve para corregir una memoria sin que cambie el hecho: pisa el texto y no guarda historial.
- **Papelera.** `memory_delete` manda la memoria a la papelera. Se borra 30 días después, la siguiente vez que arranca el servidor MCP o ejecutas `store`, `search` o `import`, o al momento con `memory-tool purge`. `memory_update` con `restore: true`, o `memory-tool restore <id>`, la recupera; la misma llamada vuelve vigente una memoria reemplazada. `memory_delete` con `permanent: true` la borra al instante: úsalo para algo que nunca debió guardarse, como un secreto.
- **Alternativas rechazadas.** Una memoria que registra lo que se evaluó y se descartó ("evaluamos Kafka y lo descartamos por coste") sigue siendo conocimiento válido, así que no es un estado: guárdala con `rejected: true` (`--rejected`). La búsqueda la devuelve etiquetada con `rejected: true` y siempre después de las aceptadas, para que no pase por la respuesta a "¿qué usamos?".

Donde se pide un id bastan sus primeros 8 caracteres (los que muestran `list` y el contexto de inicio), si coinciden con una sola memoria.

Una base de datos escrita antes de que existieran estos campos (esquema v2) se migra al abrirla, después de guardar una copia en `memory.db.v2.bak`. Todas las memorias quedan `active`, y las que la búsqueda ocultaba porque todo su texto llevaba una frase como "descartamos" o "se descartó" se marcan `rejected`, una sola vez. Corrige una marca equivocada con `memory_update` y `rejected: false`.

### Memorias globales

Una memoria pertenece a un proyecto, salvo las globales, que valen en todos. Son para lo que se cumple en cualquier repositorio: tus preferencias y convenciones, o datos de tu máquina. Un hecho de un proyecto se queda en ese proyecto.

- **Guardar.** `memory_store` con `scope: "global"` (`--global` en la CLI). No hace falta `project_id`.
- **Buscar.** Toda búsqueda en un proyecto busca también en las memorias globales, en el mismo ranking, y las devuelve etiquetadas con `scope: "global"`. `memory_search` con `scope: "global"` (`search --global`) busca solo en ellas.
- **Promover.** `memory_update` con `scope: "global"` saca una memoria de su proyecto y conserva su id y sus fechas. No hay vuelta atrás: bórrala y guárdala en el proyecto.
- **Reemplazar.** Una memoria global se reemplaza con otra global: guarda con `supersedes` y `scope: "global"`.

Se guardan bajo el id de proyecto reservado `@global`, que es el que muestran `list --all` y los archivos exportados; `list --global` lista solo esas.

### Duplicados y actualización

Si guardas algo casi idéntico (similitud >= 0,94, calibrada con los modelos reales) a una memoria vigente del mismo proyecto o a una global, `memory_store` no guarda y responde `stored: false` con `duplicate_of` (id, tipo, contenido y similitud) y un aviso. Si el hecho cambió, vuelve a guardar con `supersedes` y ese id. Si solo corriges el texto, llama a `memory_update` con ese id (acepta `content`, `kind`, `metadata`, `rejected` y `restore`; conserva `id` y fecha de creación). Si es otra cosa, repite con `force: true`. En la CLI, `store` imprime el aviso y sale con código 0; `--force` guarda igualmente.

### Exportar e importar

`export` escribe un JSON con `format: "memory-tool-export"`, `version: 2`, `exported_at` y la lista de memorias (`id`, `project_id`, `kind`, `content`, `metadata`, `created_at`, `updated_at`, `status`, y `superseded_by` y `rejected` cuando aplican). Lleva las memorias vigentes y las que estas reemplazaron, no la papelera. No incluye embeddings, así que es portable entre versiones de modelo. `import` valida todo el archivo antes de escribir (otro `format`, una `version` mayor o un `kind` inválido abortan sin importar nada), conserva ids, fechas, tipos y estados, y omite las memorias cuyo id ya existe o que repiten el mismo proyecto y contenido. No aplica la detección de duplicados semántica. Los archivos con `version: 1` se siguen aceptando; sus memorias entran como vigentes.

### Contexto de inicio (`context`)

Imprime un encabezado, después las memorias globales en una sección propia (como mucho 1000 caracteres, para que nunca desplacen al proyecto) y después las memorias vigentes del proyecto por prioridad de tipo (`decision`, `preference`, `command`, `gotcha`, `project`) y, dentro de cada tipo, de más reciente a más antigua con las alternativas rechazadas al final y marcadas `(rechazada)`, hasta un presupuesto de 4000 caracteres; lo que no cabe se resume en una línea `(+N memorias más: ...)`. El proyecto sale de `--project`; si no, del campo `cwd` del JSON que el hook recibe por stdin; si no, de `MEMORY_TOOL_PROJECT` o del directorio actual. Si no hay base de datos, proyecto o memorias, no imprime nada.

## Datos

Todo vive en `~/.memory-tool/`: `memory.db` (SQLite) y `models/`. Define `MEMORY_TOOL_HOME` para usar otra carpeta.

## project_id

Cada memoria pertenece a un proyecto, o al reservado `@global` (ver Memorias globales). El proyecto se resuelve así: argumento explícito, luego la variable `MEMORY_TOOL_PROJECT`, luego el nombre de la carpeta que contiene el `.git` más cercano al directorio actual. Si nada aplica, la herramienta devuelve un error pidiendo el `project_id`.

## Modelos y recursos

Cuantizados a int8, con revisiones fijadas a un commit concreto de Hugging Face:

- Embeddings: `Xenova/multilingual-e5-small` (`onnx/model_quantized.onnx`), 384 dimensiones.
- Re-ranker: `jinaai/jina-reranker-v2-base-multilingual` (`onnx/model_quantized.onnx`).

Descarga total: unos 432 MB (una sola vez). Pico de RAM durante una búsqueda: unos 1,1 GB. Un `search` desde la CLI tarda unos 4 s porque carga los modelos; en modo `mcp` los modelos quedan cargados y las búsquedas siguientes son rápidas.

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

Cierra antes las sesiones de los agentes (en Windows el binario queda bloqueado mientras está en uso).

```bash
memory-tool uninstall                # todos los agentes; conserva tus memorias y los modelos
memory-tool uninstall codex          # solo un agente: claude-code, codex o kiro
memory-tool uninstall --delete-data  # todos los agentes, y además borra las memorias y los modelos
```

`uninstall` deshace lo que hizo `setup`, con las mismas garantías: no toca otras entradas, guarda `<archivo>.bak` la primera vez que cambia un archivo, escribe en un archivo temporal y lo renombra sobre el original, y se niega ante un archivo que no puede interpretar. En ese caso deja el archivo como está, sigue con lo demás y termina con error. Repetirlo es seguro: lo que ya no está se informa como ausente.

| Agente | Qué quita `uninstall` |
|---|---|
| `claude-code` | El servidor `memory-tool` (con `claude mcp remove memory-tool --scope user` si `claude` está en el `PATH`; si no, de `mcpServers` en `~/.claude.json`), sus hooks de `hooks.SessionStart` en `~/.claude/settings.json` y el bloque de instrucciones de `~/.claude/CLAUDE.md`. |
| `codex` | El servidor (con `codex mcp remove memory-tool` si `codex` está en el `PATH`; si no, `[mcp_servers.memory-tool]` en `~/.codex/config.toml`), sus hooks `[[hooks.SessionStart]]` en `~/.codex/config.toml` y el bloque de instrucciones de `~/.codex/AGENTS.md`. |
| `kiro` | La entrada de `~/.kiro/settings/mcp.json`, y `~/.kiro/steering/memory-tool.md` solo si sigue exactamente como lo escribió `setup` (si lo editaste, no se toca). El hook de Crew no se puede quitar desde fuera: borra el hook `AgentSpawn` en el panel de Crew (Agent Capabilities → Hooks). |

Solo se quitan los hooks propios de memory-tool, sea el comando `memory-tool context` o la forma con ruta absoluta; un grupo de hooks que queda vacío se va con ellos. Si `CLAUDE.md` o `AGENTS.md` solo tenían el bloque de instrucciones, el archivo se borra. Si los marcadores del bloque están mal formados o duplicados, el archivo no se toca.

**Tus datos se conservan salvo que pidas lo contrario.** `uninstall` nunca borra memorias ni modelos por defecto. Con `--delete-data` borra `memory.db` (con `memory.db-wal`, `memory.db-shm` y las copias `memory.db.v<N>.bak`) y la carpeta `models` de `~/.memory-tool` (o de `MEMORY_TOOL_HOME`), y después la propia carpeta si no queda nada más dentro. El flag solo sirve para una desinstalación completa, no junto con un agente. Para guardar antes una copia de tus memorias, ejecuta `memory-tool export memorias.json`.

Lo que queda por tu cuenta:

1. Borra el binario. `uninstall` imprime su ruta, porque en Windows un programa en ejecución no puede borrarse a sí mismo: `~/.cargo/bin/memory-tool` (`memory-tool.exe` en Windows), o `cargo uninstall memory-tool` si lo instalaste con `cargo`.
2. Si tenías definida `HF_HOME`, los modelos están en esa caché de Hugging Face y no en `~/.memory-tool/models`, y `--delete-data` no los toca. Borra solo sus carpetas `models--Xenova--multilingual-e5-small`, `models--intfloat--multilingual-e5-small` y `models--jinaai--jina-reranker-v2-base-multilingual`; el resto puede ser de otras herramientas.
3. `setup` y `uninstall` dejaron una copia del archivo original de cada agente que editaron directamente: `~/.claude.json.bak`, `~/.claude/settings.json.bak`, `~/.claude/CLAUDE.md.bak`, `~/.codex/config.toml.bak`, `~/.codex/AGENTS.md.bak` o `~/.kiro/settings/mcp.json.bak`. Bórralas cuando ya no las necesites (no las restaures encima: pueden ser antiguas).

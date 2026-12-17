# Slice 9: Binario único local-first (sin Docker)

## Intención

Convertir memory-tool en una herramienta que se instala con un comando y funciona sin levantar nada, al estilo de [engram](https://github.com/Gentleman-Programming/engram): un único ejecutable que el agente lanza por MCP (stdio) y que guarda todo en un archivo SQLite local, con los modelos de embeddings y re-ranking corriendo dentro del propio proceso.

**Por qué:** la versión actual (Axum + Postgres/pgvector + Ollama en Docker Compose) exige Docker, compilar dentro del contenedor, descargar modelos a mano, `docker compose exec` con rutas absolutas y GPU NVIDIA. No es un proyecto de producción: lo que importa es que sea **funcional y fácil de instalar** para un usuario y sus agentes de programación.

No hay memorias existentes que conservar: se empieza de cero, sin migración ni importación.

## Objetivos

- Un ejecutable `memory-tool` (Windows x64 primero; macOS arm64 y Linux x64 desde el mismo pipeline de releases).
- Instalación en un comando desde GitHub Releases (instalador PowerShell en Windows, shell script en macOS/Linux) y configuración del agente en otro: `memory-tool setup <agente>`.
- Cero servicios externos en tiempo de ejecución: sin Docker, sin Postgres, sin Ollama, sin servidor HTTP. Lo único que se descarga después de instalar son los modelos, una vez.
- Búsqueda en español e inglés al menos tan buena como la actual, medida con los escenarios de `scripts/benchmark_rag.ps1` portados a un test en Rust.
- Herramientas MCP `memory_store`, `memory_search` y `memory_delete`, con `project_id` opcional (deducido del repositorio git).

## No-objetivos

- Sin API HTTP ni `openapi.json` (se eliminan). MCP cubre el uso real.
- Sin sincronización entre máquinas, nube, TUI ni modo multiusuario.
- Sin importación desde Postgres.
- Sin soporte de Postgres/Ollama como backend alternativo. El código anterior queda en la etiqueta git `v0.1-docker`.
- Sin GPU: los modelos corren en CPU.

## Anti-objetivos (fracaso aunque "funcione")

- Que instalar requiera Docker, Rust, Python, Node o pasos manuales de descarga de modelos.
- Que el binario necesite DLLs sueltas (p. ej. `onnxruntime.dll`) junto al `.exe` para arrancar en una máquina limpia.
- Que la primera llamada del agente se quede minutos descargando modelos sin aviso: la descarga ocurre en `setup` (o en `doctor`), con progreso visible en la terminal.
- Que stdout del modo `mcp` lleve algo que no sea JSON-RPC (logs y progreso van a stderr).
- Que `setup` borre o pise otros servidores MCP ya configurados en el archivo del agente.

## Restricciones

- Rust edición 2021, sin `.unwrap()` en código de producción (regla de `AGENT.md`), TDD: test que falla primero, luego implementación.
- `fastembed` 8 exige Rust ≥ 1.88. Es síncrono, así que el binario puede ser completamente síncrono (sin Tokio).
- En la máquina de desarrollo (Windows) hoy no hay Rust ni Visual Studio Build Tools: instalar `rustup` (toolchain MSVC) y Build Tools con la carga de trabajo C++ es el primer paso del plan. Los usuarios finales no lo necesitan.
- El instalador de un comando sin autenticación requiere que el repositorio de GitHub (`jacques234/memory-tool`) sea público. Si no lo es, la alternativa documentada es `cargo install --git ...` o descargar el binario a mano.
- Cada sesión de agente lanza su propio proceso `memory-tool mcp`; varios procesos comparten el mismo archivo SQLite a la vez.

## Enfoques considerados

1. **Mantener Docker y empaquetarlo mejor** (Dockerfile release, `ollama-init`, MCP por HTTP en `/mcp`). Menos reescritura, pero sigue exigiendo Docker Desktop y ~3 contenedores: no cumple "sin Docker". Descartado.
2. **Binario único con dos backends** (SQLite por defecto, Postgres/Ollama opcional tras una *cargo feature*). Flexibilidad para un uso en equipo que hoy no existe, a costa de duplicar SQL, tests y configuración. Descartado por YAGNI.
3. **Binario único local-first, solo SQLite + modelos embebidos.** Elegido: es lo que se pidió, lo más simple de mantener y permite sustituir el re-ranker LLM (y sus parches) por un cross-encoder real.

## Diseño

### Experiencia de uso

```powershell
irm https://github.com/jacques234/memory-tool/releases/latest/download/memory-tool-installer.ps1 | iex
memory-tool setup claude-code
```

Comandos (CLI con `clap`):

| Comando | Qué hace |
|---|---|
| `memory-tool mcp` | Servidor MCP por stdio. Es lo que lanza el agente. |
| `memory-tool setup <agente>` | Escribe la configuración MCP del agente apuntando a la ruta absoluta del ejecutable actual, y descarga los modelos con progreso. Agentes: `claude-code`, `codex`, `kiro`. Idempotente. |
| `memory-tool doctor` | Comprueba carpeta de datos, base de datos (abre, versión de esquema, FTS5 disponible), modelos (presentes, cargan, dimensión esperada) y configuración de cada agente. Imprime qué falla y cómo arreglarlo. Código de salida ≠ 0 si algo falla. |
| `memory-tool store <texto> [--project p]` y `memory-tool search <consulta> [--project p]` | Para probar a mano sin agente. Misma lógica que las herramientas MCP. |

`setup` por agente:
- **claude-code:** si el comando `claude` está en el PATH, ejecuta `claude mcp add --scope user memory-tool -- "<exe>" mcp` (y lo reemplaza si ya existe). Si no, imprime ese comando para que el usuario lo ejecute.
- **codex:** si el comando `codex` está en el PATH, ejecuta `codex mcp add memory-tool -- "<exe>" mcp` (reemplazando la entrada si existe). Si no, añade o actualiza la tabla `[mcp_servers.memory-tool]` (`command`, `args = ["mcp"]`) en `~/.codex/config.toml`, conservando el resto del archivo (editar con `toml_edit` para no perder comentarios ni formato).
- **kiro:** fusiona la entrada `memory-tool` en `~/.kiro/settings/mcp.json` (ámbito de usuario), conservando las demás.

Las rutas y comandos de Codex y Kiro se verifican contra su documentación actual antes de implementarlos. Kimi Code y Cursor no se soportan en este slice.

Antes de modificar un JSON existente se guarda una copia `.bak`. Si el JSON existente no parsea, `setup` no lo toca y lo dice.

### Datos

- Carpeta: `~/.memory-tool/` (en Windows `%USERPROFILE%\.memory-tool\`), sobrescribible con `MEMORY_TOOL_HOME`.
  - `memory.db`: SQLite (crate `rusqlite` con `bundled`, que incluye FTS5).
  - `models/`: caché de fastembed (`with_cache_dir`).
- SQLite en modo WAL con `busy_timeout` (p. ej. 5 s) para que varios procesos `mcp` convivan.
- Esquema gestionado por el binario con `PRAGMA user_version` y migraciones embebidas que se aplican al abrir.

Esquema propuesto:

```sql
memories (
  id TEXT PRIMARY KEY,            -- UUID v4
  project_id TEXT NOT NULL,
  content TEXT NOT NULL,          -- texto completo que se devuelve al agente
  metadata TEXT NOT NULL DEFAULT '{}',  -- JSON
  created_at TEXT NOT NULL        -- RFC 3339 UTC
);
chunks (
  id INTEGER PRIMARY KEY,
  memory_id TEXT NOT NULL REFERENCES memories(id) ON DELETE CASCADE,
  project_id TEXT NOT NULL,
  ord INTEGER NOT NULL,
  text TEXT NOT NULL,
  embedding BLOB NOT NULL         -- f32 little-endian, normalizado
);
chunks_fts USING fts5(text, content='chunks', content_rowid='id',
                      tokenize='unicode61 remove_diacritics 2');
```

Toda memoria tiene al menos un chunk: una idea corta es un único chunk igual al contenido; un texto de varios párrafos se fragmenta con la lógica actual de `split_into_chunks` (se conserva). Esto sustituye al esquema padre/hijo de Postgres y hace que la búsqueda siempre opere sobre chunks y devuelva la memoria completa.

`store` inserta memoria y chunks en una sola transacción, con los embeddings calculados en lote antes de abrirla.

### Modelos (fastembed, ONNX en CPU)

- **Embeddings:** `intfloat/multilingual-e5-small` (contenido mayoritariamente en español). Usa los prefijos que el modelo espera: `passage: ` al guardar, `query: ` al buscar.
- **Re-ranker:** `jinaai/jina-reranker-v2-base-multilingual`.
- Los modelos se cargan de forma perezosa en la primera operación que los necesita (el `initialize` de MCP responde al instante). El re-ranker se carga solo al buscar, nunca al guardar.
- Si los modelos no están descargados, `memory-tool mcp` **no** los descarga: la herramienta devuelve un error claro ("ejecuta `memory-tool setup <agente>` o `memory-tool doctor`"). La descarga solo ocurre en `setup` y `doctor`, en una terminal con progreso visible. *(Decisión de Claude: dentro de un agente stderr no se ve y una descarga de cientos de MB puede superar el tiempo de espera de la herramienta.)*
- **Presupuesto de memoria** (*decisión de Claude*): cada sesión de agente lanza su propio proceso, así que el objetivo es ≤ ~1 GB de RAM por proceso con ambos modelos cargados, y ≤ ~1 GB de descarga total. El par sin cuantizar (e5-small + jina v2) se estima en ~1,6 GB, por encima. Se empieza por variantes cuantizadas o más pequeñas cuando fastembed las ofrezca, y el benchmark decide si el re-ranker se queda: si el benchmark pasa sin él, se elimina.
- Se fija en la base de datos qué modelo de embeddings la creó; si no coincide con el del binario, `doctor` lo reporta y la búsqueda devuelve un error claro en vez de resultados basura.
- El build usa los binarios de ONNX Runtime enlazados estáticamente (`ort` con `download-binaries`), de modo que el `.exe` no necesita DLLs aparte.

### Búsqueda

1. Calcular el embedding de la consulta.
2. **Vectorial:** leer los chunks del proyecto (filtrados por metadata) y calcular similitud coseno en Rust por fuerza bruta. Con miles a decenas de miles de chunks es del orden de milisegundos; no hace falta índice.
3. **Léxica:** consulta FTS5 sobre `chunks_fts` limitada al proyecto, con los términos de la consulta unidos por OR y sin stopwords (se conserva `clean_lexical_query`), ordenada por `bm25`.
4. **Fusión RRF** en Rust (k = 60) agrupando por `memory_id`; cada memoria se queda con su mejor chunk.
5. **Re-ranking** de los `max(limit * 3, 10)` mejores candidatos con el cross-encoder, usando el **texto del chunk que coincidió** (no el inicio de la memoria). Se descartan los que quedan por debajo de un umbral de relevancia.
6. **Recencia en la puntuación final** (*decisión de Claude*): al score final (re-ranker, o RRF si no hay re-ranker) se le suma un bono pequeño que decae con la edad (vida media 30 días, como hoy), aplicado **después** del re-ranking. Así, entre dos memorias casi idénticas gana la más reciente (escenario 6 del benchmark), sin que una memoria nueva pero irrelevante adelante a una relevante. Se devuelven hasta `limit`.
7. Si el re-ranker falla, se devuelve el orden RRF con un umbral de similitud coseno, y el fallo se escribe en stderr.

Filtro de metadata: contención JSON, igual que `@>` en Postgres (un objeto contiene al otro si cada clave del filtro existe con un valor que a su vez lo contiene; arrays y escalares por igualdad). Implementado en Rust.

Los umbrales (coseno mínimo, relevancia mínima del re-ranker) son constantes con nombre en un único módulo y se calibran con el benchmark.

La heurística de frases de negación (`is_discarded_decision`) y el ajuste `max(8.0)` **no se portan**: el benchmark debe pasar sin ellos. Solo si el escenario de "opción descartada" falla con el cross-encoder se reintroduce algo, y el plan lo trata como paso explícito.

### Herramientas MCP

Se conserva el servidor JSON-RPC actual (`src/mcp/`), pasado a síncrono y llamando al servicio directamente en vez de por HTTP.

- `memory_store { content, project_id?, metadata? }` → `{ id, project_id, content, metadata, created_at }`.
- `memory_search { query, project_id?, limit? = 10, metadata? }` → lista de `{ id, project_id, content, metadata, created_at, score }`. Nunca incluye embeddings.
- `memory_delete { id }` → `{ deleted: true|false }`.

Resolución de `project_id` (*decisión de diseño de Claude*): no está comprobado que todos los agentes lancen un servidor MCP de ámbito de usuario dentro de la carpeta del proyecto (algunos podrían lanzarlo en la carpeta personal), y mezclar memorias de proyectos en silencio rompe el aislamiento. Por eso:

1. Si el agente pasa `project_id`, se usa ese.
2. Si no, y la variable de entorno `MEMORY_TOOL_PROJECT` está definida, se usa esa.
3. Si no, y el directorio de trabajo del proceso está dentro de un repositorio git (buscando `.git` hacia arriba), se usa el nombre de la carpeta raíz del repositorio.
4. Si no, la herramienta devuelve un error claro pidiendo `project_id` explícito. **Nunca** se usa el nombre de la carpeta actual ni un valor por defecto compartido.

Las descripciones de las herramientas y las `instructions` de `initialize` piden al agente que pase siempre `project_id` con el nombre del repositorio. La deducción es solo un respaldo. El valor resuelto se devuelve en cada respuesta para que el agente lo vea. `doctor` informa del `project_id` que se resolvería en el directorio actual.

### Arquitectura de código

Se mantiene la separación por capas de `AGENT.md`, adaptada:

- `domain/`: modelos (`Memory`, `SearchHit`), errores, y los traits `Embedder` y `Reranker` (para poder testear con implementaciones falsas deterministas).
- `infrastructure/`: `store.rs` (SQLite: esquema, migraciones, consultas), `models.rs` (fastembed), `paths.rs` (carpeta de datos), `agents.rs` (escritura de configuración de agentes).
- `services/`: `MemoryService` (fragmentar, guardar, buscar, fusionar, re-rankear, borrar), `project.rs` (resolución de `project_id`).
- `mcp/`: protocolo y herramientas.
- `cli.rs` / `main.rs`: comandos `clap`.

Se eliminan: `routes/`, `ollama_client.rs`, `memory_api_client.rs`, `database.rs`, `src/bin/memory_mcp.rs`, `migrations/`, `docker-compose.yml`, `.env.example`, `openapi.json`, `.kimi-code/mcp.json` (apuntaba a una ruta que no existe), y los tests de HTTP, Postgres y OpenAPI. Antes de borrar, se crea la etiqueta `v0.1-docker`.

### Tests

- **Unitarios / integración rápidos** (sin modelos): con un `Embedder` falso determinista y SQLite en un directorio temporal. Cubren esquema y migraciones, transacción de `store`, fragmentación, filtro de metadata, RRF, aislamiento por proyecto, `delete`, resolución de `project_id`, fusión de la configuración de `setup` (JSON de Kiro, TOML de Codex) sin pisar otras entradas, y el protocolo MCP (se adaptan los tests actuales de `tests/mcp_server.rs`).
- **Benchmark de calidad** (con modelos reales, `#[ignore]`, se ejecuta con `cargo test -- --ignored`): porta **los 8 escenarios** de `scripts/benchmark_rag.ps1` (decisión activa frente a descartada, dato concreto dentro de un post-mortem largo, código de error exacto, aislamiento entre proyectos, memoria reciente frente a antigua casi idéntica, consultas fuera de dominio que deben devolver vacío). Debe pasar entero. Para el escenario de recencia, el servicio permite fijar `created_at` al guardar desde los tests (función interna, no expuesta por MCP). El script PowerShell se elimina después.
- `cargo fmt --check` y `cargo clippy -- -D warnings` limpios.

### Distribución

- `dist` (cargo-dist) genera el workflow de GitHub Actions: al empujar una etiqueta `vX.Y.Z` compila para Windows x64, macOS arm64 y Linux x64, publica los binarios en Releases y genera `memory-tool-installer.ps1` y `memory-tool-installer.sh`.
- **Alcance del slice: release preparada, no publicada** (decisión del usuario). El slice termina con el workflow de `dist` en el repositorio y con el binario release compilado en la máquina de desarrollo y probado de punta a punta (`setup claude-code`, `store`/`search` desde Claude Code, `doctor`). No se empujan etiquetas, no se publica ninguna release y no se cambia la visibilidad del repositorio: eso lo hace el usuario cuando quiera. La etiqueta `v0.1-docker` se crea solo en local.
- README nuevo: qué es, instalación en 2 comandos (indicando que el instalador requiere una release publicada y el repositorio público; mientras tanto, `cargo install --git` o compilar con `cargo build --release`), agentes soportados, dónde están los datos, `doctor`, cómo desinstalar (borrar el binario y `~/.memory-tool`).
- `AGENT.md` y `BACKLOG.md` se actualizan con el stack nuevo y el Slice 9.

## Decisiones de quien construya

- Tamaño de lote de embeddings, número de hilos de ONNX y estructura interna exacta de módulos.
- Valores concretos de los umbrales, siempre que el benchmark pase.
- Si los modelos elegidos resultan inviables (no cargan en Windows, o el par supera ~1,5 GB de descarga), sustituirlos por otro modelo multilingüe de fastembed (`paraphrase-multilingual-MiniLM-L12-v2Q` para embeddings; `bge-reranker-v2-m3` o prescindir del re-ranker para re-ranking) y anotar la razón en el plan; el benchmark decide.
- Formato exacto de la salida de `doctor` y de la CLI de prueba.

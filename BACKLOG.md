# Backlog: memory-tool

> Estado actual: rama `main`. Slice 11 (publicación y primera impresión) completado; los slices 0-8 corresponden a la pila Docker anterior, sustituida en el slice 9.

## Slice 0: Infraestructura y Entorno

- [x] Crear `docker-compose.yml` con servicios: postgres (pgvector), ollama, memory_api.
- [x] Configurar variables de entorno y mapeo de volúmenes.
- [x] Escribir migración inicial `001_init.sql` (CREATE EXTENSION vector; CREATE TABLE agent_memory con `project_id` e índices).
- [x] Levantar contenedores y verificar conexión manual a BD y a Ollama (descargar modelo `nomic-embed-text`).

## Slice 1: Cliente Ollama (Rust)

- [x] Configurar `Cargo.toml` con `reqwest`, `tokio`, `serde`, `serde_json`.
- [x] Escribir test fallido: `test_generate_embedding_returns_vector`.
- [x] Implementar función `generate_embedding(text: &str) -> Result<Vec<f32>, Error>`.
- [x] Pasar el test conectando a la API real/mock de Ollama.

## Slice 2: Capa de Persistencia Base (Vectores Crudos)

- [x] Añadir `sqlx` (con features postgres, uuid, json) al `Cargo.toml`.
- [x] Crear los modelos de dominio base (`MemoryRecord`).
- [x] Implementar `store_memory` (inserción básica).
- [x] Implementar `search_similar` (solo búsqueda por vector `<=>`).
- [x] Hacer que los tests pasen contra una BD de prueba local (sin filtrar proyectos aún).

## Slice 3: Persistencia Avanzada (Namespaces por Proyecto)

- [x] Escribir test fallido: `test_search_filters_by_project_id` (debe recuperar vectores de 'proyecto-A' e ignorar los más cercanos si son de 'proyecto-B').
- [x] Modificar `store_memory` para requerir el parámetro `project_id`.
- [x] Modificar `search_similar` para incluir la cláusula `WHERE project_id = $1` antes del cálculo de distancia vectorial.
- [x] Implementar filtrado opcional por claves dentro de la columna `JSONB` `metadata`.

## Slice 4: Orquestación y API (Axum)

- [x] Añadir `axum` y configurar el enrutador principal y estructura de capas (`routes/`, `services/`, `infrastructure/`).
- [x] Crear `AppState` para compartir el pool de `sqlx` y el cliente HTTP.
- [x] Implementar handler `POST /memory/store` validando que `project_id` exista.
- [x] Implementar handler `POST /memory/search`.
- [x] Escribir tests HTTP (mockeando Ollama).

## Slice 5: Adaptador de Agentes (MCP / CLI)

- [x] Generar archivo `openapi.json` o manifiesto MCP.
- [x] Documentar el payload exacto de entrada y salida para configuración de herramientas en Claude, Cursor o Kiro.

## Slice 6: Búsqueda Híbrida (Full-Text + Vectorial con RRF)

- [x] Añadir migración `002_hybrid_search.sql` con índice GIN de texto completo (`spanish` + `simple`).
- [x] Implementar `search_hybrid` combinando similitud vectorial (`<= 0.48`), coincidencia léxica (`ts_rank_cd`) y decaimiento temporal (`Time-Weighted Decay`, vida media 30 días) mediante Reciprocal Rank Fusion (RRF).
- [x] Conectar `MemoryService::search` a `search_hybrid` y verificar con tests de persistencia y HTTP.

## Slice 7: Recuperación de Documento Padre (Parent-Document Retrieval)

- [x] Añadir migración `003_parent_document.sql` con columna `parent_id` e índice.
- [x] Implementar fragmentación automática en `MemoryService::store` para resúmenes o textos de varios párrafos (`store_child_memory`), manteniendo ideas cortas como registro único.
- [x] Agrupar candidatos por `COALESCE(parent_id, id)` en `search_hybrid` para devolver siempre el documento padre completo y sin duplicados.


## Slice 8: Re-ranking con Cross-Encoder (Fuera de la BD)

- [x] Implementar `OllamaClient::rerank_documents` contra `/api/generate` usando `qwen2.5:0.5b` (configurable con `OLLAMA_RERANK_MODEL`) y esquema JSON estructurado (`scores: [{index, score}]`).
- [x] Orquestar búsqueda en 2 etapas en `MemoryService::search`: recuperar candidatos de `search_hybrid`, cortocircuitar cuando hay `<= 1` candidato, re-ordenar por score de Cross-Encoder y descartar candidatos con `score < 3.0` (ej. opciones descartadas o negaciones).
- [x] Verificar con tests unitarios/HTTP y prueba en vivo contra `qwen2.5:0.5b`.

## Slice 9: Binario único local-first

- [x] Sustituir Axum + Postgres/pgvector + Ollama por un ejecutable síncrono `memory-tool` con SQLite (FTS5) y búsqueda vectorial por fuerza bruta.
- [x] Embeddings (`multilingual-e5-small`, int8) y re-ranking (`jina-reranker-v2`, int8) en proceso con fastembed, con revisiones de Hugging Face fijadas.
- [x] Servidor MCP por stdio (`memory_store`, `memory_search`, `memory_delete`) y CLI (`mcp`, `setup`, `doctor`, `store`, `search`).
- [x] `setup` para Claude Code, Codex y Kiro, sin pisar otras entradas y con copia `.bak`.
- [x] Benchmark RAG de 8 escenarios portado a `tests/benchmark.rs`.
- [x] Distribución con `dist` (instaladores `shell` y `powershell`), README y documentación.

## Slice 10: Ciclo de vida de las memorias

- [x] Tipos de memoria (`project`, `decision`, `gotcha`, `command`, `preference`) con esquema SQLite v2 (`kind`, `updated_at`) y migración automática desde v1.
- [x] Detección de duplicados en `memory_store` (`stored: false` + `duplicate_of`, umbral 0,94, `force`) y nueva herramienta `memory_update`.
- [x] CLI `list`, `export` e `import` (formato `memory-tool-export` v1, sin embeddings).
- [x] `memory-tool context` y `setup` instala el hook `SessionStart` y las instrucciones en Claude Code y Codex; en Kiro Crew imprime los pasos del panel y crea el steering si no existe.
- [x] `doctor` informa del hook y de las instrucciones por agente; README y documentación al día.

## Slice 11: Publicación y primera impresión

- [x] Compilar Linux en `ubuntu-24.04` (el onnxruntime precompilado exige glibc 2.38) y publicar la release `v0.1.1` para Windows x64 y Linux x64. macOS queda fuera: los runners de GitHub no tomaban el job.
- [x] CI (`.github/workflows/ci.yml`): `fmt`, `clippy` y tests en Linux y Windows en cada push a `main` y en cada pull request.
- [x] Tests de hooks portables a Unix (los ejecutables falsos necesitan permiso de ejecución).
- [x] README principal en inglés (`README.md`) con la versión en español en `README.es.md`.
- [x] Metadatos del paquete en `Cargo.toml` (`license`, `readme`, `keywords`, `categories`).

## Slice 12: Salir y actualizar sin dolor

- [x] `memory-tool uninstall [agente]`: deshace `setup` (servidor MCP, hook de inicio e instrucciones) en un agente o en los tres, con las mismas garantías (no toca entradas ajenas, se niega ante archivos que no puede interpretar, escritura atómica con `.bak`).
- [x] Los datos se conservan por defecto; `--delete-data` (solo en la desinstalación completa) borra `memory.db`, sus copias y `models/`, y nada más de la carpeta de datos.
- [x] Copia automática `memory.db.v<N>.bak` antes de migrar el esquema, y error claro ante una base de datos más nueva que el binario.
- [x] `README.md` y `README.es.md` documentan `uninstall` y la actualización, a la par.

## Slice 13: Estado de las memorias

- [x] Esquema SQLite v3: `status` (`active`, `superseded`, `deleted`), `superseded_by`, `rejected` y `deleted_at`; migración automática desde v2 con copia previa.
- [x] Reemplazo con historial: `memory_store` con `supersedes` guarda la nueva y marca la anterior como `superseded` en una transacción; `memory_search` con `include_superseded`.
- [x] Papelera: `memory_delete` deja de borrar (purga a los 30 días, `permanent: true` para borrar ya), `memory_update` con `restore`, y CLI `restore`, `purge` y `list --status`.
- [x] Alternativas rechazadas: marca `rejected` que pone quien guarda; la búsqueda las etiqueta y las ordena después de las aceptadas. Sustituye a la lista de frases en español que tenía `ranking.rs`.
- [x] Ids cortos (8 caracteres) donde se pide un id; export v2 con historial y sin papelera.
- [x] `README.md`, `README.es.md`, instrucciones del agente y descripciones de las herramientas al día.

## Slice 14: Memorias globales

- [x] Proyecto reservado `@global` (sin tabla ni migración): `memory_store` con `scope: "global"` y CLI `--global` en `store`, `search` y `list`.
- [x] Toda búsqueda en un proyecto incluye las globales en el mismo ranking, etiquetadas con `scope: "global"`; también cuentan al detectar duplicados.
- [x] `memory_update` con `scope: "global"` promueve una memoria de proyecto conservando id y fechas.
- [x] El contexto de inicio lleva primero una sección global con tope propio (1000 de 4000 caracteres).
- [x] `README.md`, `README.es.md`, instrucciones del agente y descripciones de las herramientas al día.

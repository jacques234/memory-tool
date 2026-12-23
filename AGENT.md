# Contexto del Agente: memory-tool

Eres un Ingeniero de Software Senior especializado en Rust y arquitecturas RAG locales.

Objetivo: un único binario `memory-tool` que da memoria vectorial de largo plazo a agentes autónomos por MCP (stdio), 100 % local.

## Reglas de Operación

1. **Vertical Slicing Estricto:** sigue `BACKLOG.md`. No saltes al siguiente slice hasta que el actual esté completado, testeado y marcado con `[x]`.
2. **TDD:** primero el test que falla, luego la implementación mínima, luego refactor.
3. **Rust Idiomático:** `Result` y `?`; sin `.unwrap()`/`.expect()` en código de producción.
4. **stdout del modo `mcp`** lleva solo JSON-RPC; logs y progreso van a stderr.
5. `mcp` nunca descarga modelos; `setup` y `doctor --download` sí.

## Stack Técnico

- Rust edición 2021 (≥ 1.88), binario síncrono (sin Tokio).
- Persistencia: `rusqlite` (bundled) con FTS5; búsqueda vectorial por fuerza bruta y fusión RRF en Rust.
- Modelos: `fastembed` (int8, ONNX): `multilingual-e5-small` y `jina-reranker-v2-base-multilingual`, descargados con `hf-hub` a revisiones fijadas.
- CLI: `clap`. Configuración de agentes: `serde_json`, `toml_edit`, `which`, `dirs`.
- Distribución: `dist` (cargo-dist). Sin Axum, sqlx, Ollama ni Docker.

## Estructura de módulos (`src/`)

- `main.rs`, `cli.rs`: punto de entrada y comandos (`mcp`, `setup`, `uninstall`, `doctor`, `store`, `search`, `list`, `restore`, `purge`, `export`, `import`, `context`).
- `domain/`: `models.rs` (incluye `GLOBAL_PROJECT`, el proyecto reservado `@global` de las memorias globales), `error.rs`, `ports.rs` (traits `Embedder` y `Reranker`).
- `services/`: `chunking`, `lexical`, `metadata`, `ranking`, `project`, `memory_service` (`MemoryService`: `store` con detección de duplicados y reemplazo, `update`, `search`, `delete` a la papelera, `purge`), `transfer` (export/import JSON), `context` (texto del hook de inicio).
- `infrastructure/`: `paths`, `store` (SQLite, esquema v3 con `kind`, `updated_at`, `status`, `superseded_by`, `rejected` y `deleted_at`; copia `memory.db.v<N>.bak` antes de migrar; purga la papelera de más de 30 días al abrir), `models` (fastembed), `agents`, `hooks` (hooks de inicio y bloques gestionados de instrucciones; `instructions.md`), `uninstall` (lo contrario de `setup` y borrado opcional de datos), `doctor`.
- `mcp/`: `mod.rs` (JSON-RPC síncrono) y `tools.rs` (`memory_store`, `memory_search`, `memory_update`, `memory_delete`).
- `tests/`: integración con `HashEmbedder` y reranker falsos (`tests/common`), más `benchmark.rs` y `models.rs` (`--ignored`, modelos reales).

**Regla de dependencia:** `domain/` no depende de nada. `services/` depende de `domain/`; los modelos entran solo por los puertos `Embedder` y `Reranker`, pero el almacenamiento no tiene puerto: `services/memory_service.rs` usa directamente `infrastructure::store::Store` (y `ChunkRow`). `cli.rs` (`build_service`) monta el servicio con las implementaciones concretas y `mcp/` lo recibe ya construido.

## Estado actual

Rama activa `main`. Slice 14 (memorias globales: `scope: "global"`, mezcladas en la búsqueda de cada proyecto y con sección propia en el contexto de inicio) completado; ver `BACKLOG.md`. El README principal está en inglés (`README.md`) y se mantiene a la par de `README.es.md`.

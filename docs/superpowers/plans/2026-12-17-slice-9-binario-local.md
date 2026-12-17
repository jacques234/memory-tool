# Slice 9: Binario único local-first — Plan de implementación

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Sustituir la pila Docker (Axum + Postgres/pgvector + Ollama) por un único ejecutable `memory-tool` que habla MCP por stdio, guarda en SQLite local y ejecuta embeddings y re-ranking en el propio proceso.

**Architecture:** Binario síncrono (sin Tokio). `MemoryService` orquesta un `Store` (SQLite + FTS5) y dos puertos (`Embedder`, `Reranker`) definidos en `domain/`, con implementaciones reales sobre fastembed y falsas deterministas para tests. La búsqueda es vectorial por fuerza bruta + FTS5, fusionadas con RRF en Rust, re-rankeadas sobre el chunk que coincidió y con bono de recencia al final. La CLI (`clap`) expone `mcp`, `setup`, `doctor`, `store` y `search`.

**Tech Stack:** Rust ≥ 1.88 (edición 2021), `rusqlite` (`bundled`), `fastembed` 8, `serde`/`serde_json`, `uuid` (v4), `chrono`, `clap` (derive), `toml_edit`, `dirs`, `which`; dev: `tempfile`. Distribución: `dist` (cargo-dist).

**Spec:** `docs/superpowers/specs/2026-12-17-slice-9-binario-local-design.md`

## Global Constraints

- Rust edición 2021, toolchain MSVC en Windows, `rust-version = "1.88"`.
- Sin `.unwrap()`/`.expect()` en código de producción; en tests se devuelve `Result` y se usa `?`.
- TDD: cada comportamiento nuevo empieza con un test que falla.
- stdout del modo `mcp` lleva solo JSON-RPC (una línea por mensaje); logs y progreso van a stderr.
- Carpeta de datos: `MEMORY_TOOL_HOME` si está definida; si no, `~/.memory-tool/`. Dentro: `memory.db` y `models/`.
- Modelos por defecto: embeddings `intfloat/multilingual-e5-small` (dimensión 384, prefijos `passage: ` / `query: `); re-ranker `jinaai/jina-reranker-v2-base-multilingual`.
- `memory-tool mcp` nunca descarga modelos; si faltan, error con el texto exacto: `los modelos no están descargados: ejecuta "memory-tool setup <agente>" o "memory-tool doctor"`.
- Presupuesto: ≤ ~1 GB de RAM por proceso con ambos modelos cargados y ≤ ~1 GB de descarga total.
- `setup` nunca borra ni pisa otras entradas del archivo del agente; guarda `<archivo>.bak` antes de modificar un archivo existente y no toca un archivo que no parsea.
- Agentes soportados: `claude-code`, `codex`, `kiro`. Nada de Kimi ni Cursor.
- No se empujan etiquetas ni ramas, no se publica ninguna release y no se cambia la visibilidad del repositorio.
- Commits: el hook del repositorio obliga a que la sesión principal delegue los commits en un subagente con `model: "haiku"`; los subagentes que implementan una tarea hacen su propio commit con los comandos del paso. Mensajes de commit en estilo Conventional Commits, como el historial.
- Toda la rama de trabajo es `feature/slice-9-binario-local`.

## Review Focus

1. **`claude` y `codex` instalados con npm en Windows son shims `.cmd`**: `std::process::Command::new("claude")` no los encuentra. Se espera que `setup` los localice respetando `PATHEXT` (crate `which`) y los ejecute. Test en la Tarea 7 (`finds_cmd_shim_on_path`).
2. **Rutas con espacios**: la carpeta personal del usuario es `C:\Users\DELL I7`. La ruta del ejecutable y de la base de datos deben sobrevivir intactas en JSON, TOML y argumentos de proceso. Test en la Tarea 7 (`merge_preserves_exe_path_with_spaces`).
3. **Consultas con sintaxis de FTS5** (`"`, `*`, `(`, `:`, `AND`, `NEAR`, `-`): la búsqueda debe devolver resultados normales, nunca un error de sintaxis de SQLite. Test en la Tarea 2 (`fts_query_escapes_operators`).
4. **Dos sesiones de agente escribiendo a la vez**: dos procesos con el mismo `memory.db` no deben fallar con "database is locked". Test en la Tarea 2 (`concurrent_writers_do_not_fail`).
5. **Texto largo sin puntos** (un log pegado, un párrafo de 3000 caracteres sin `. `): el fragmentador debe partirlo en chunks de ≤ 400 caracteres para que no se trunque en silencio al calcular el embedding. Test en la Tarea 1 (`splits_long_text_without_periods`).

---

## Estructura de archivos

| Archivo | Responsabilidad |
|---|---|
| `Cargo.toml` | Paquete `memory-tool` (lib `memory_tool`, bin `memory-tool`), dependencias, metadatos de `dist`. |
| `src/main.rs` | Llama a `cli::run()` y convierte el error en código de salida. |
| `src/cli.rs` | Definición `clap` y despacho de comandos. |
| `src/lib.rs` | Declara módulos. |
| `src/domain/models.rs` | `Memory`, `SearchHit`. |
| `src/domain/error.rs` | `MemoryError`. |
| `src/domain/ports.rs` | Traits `Embedder` y `Reranker`. |
| `src/services/chunking.rs` | `split_into_chunks` (portado y ampliado). |
| `src/services/lexical.rs` | `clean_lexical_query`, `fts_match_expression`. |
| `src/services/metadata.rs` | `json_contains`. |
| `src/services/ranking.rs` | `SearchConfig`, RRF, mejor chunk por memoria, recencia. |
| `src/services/project.rs` | `resolve_project`. |
| `src/services/memory_service.rs` | `MemoryService`: store, search, delete. |
| `src/infrastructure/paths.rs` | Carpeta de datos y rutas derivadas. |
| `src/infrastructure/store.rs` | SQLite: apertura, migraciones, consultas. |
| `src/infrastructure/models.rs` | `FastEmbedder`, `FastReranker`, presencia y descarga de modelos. |
| `src/infrastructure/agents.rs` | Configuración de Claude Code, Codex y Kiro. |
| `src/infrastructure/doctor.rs` | Comprobaciones de `doctor`. |
| `src/mcp/mod.rs`, `src/mcp/tools.rs` | Protocolo JSON-RPC (síncrono) y herramientas. |
| `tests/common/mod.rs` | `HashEmbedder`, `ScriptedReranker`, `FailingReranker`, helpers de tempdir. |
| `tests/store.rs`, `tests/service.rs`, `tests/mcp_server.rs`, `tests/agents.rs`, `tests/cli.rs`, `tests/benchmark.rs` | Tests de integración. |

Se eliminan (Tarea 1): `src/routes/`, `src/infrastructure/{database,ollama_client,memory_api_client}.rs`, `src/bin/memory_mcp.rs`, `migrations/`, `docker-compose.yml`, `.env.example`, `openapi.json`, `.kimi-code/`, `tests/{generate_embedding,http_memory,persistence,openapi}.rs`. Se eliminan en la Tarea 10: `scripts/benchmark_rag.ps1`, `docs/agent-integration.md`.

---

### Tarea 0: Entorno de desarrollo y punto de retorno

**Files:** ninguno.

- [ ] **Paso 1: Instalar Rust y Build Tools (lo ejecuta el usuario)**

Pedir al usuario que ejecute en PowerShell y cierre/abra la terminal después:

```powershell
winget install --id Rustlang.Rustup -e
```
```powershell
winget install --id Microsoft.VisualStudio.2022.BuildTools -e --override "--quiet --wait --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
```

- [ ] **Paso 2: Verificar el toolchain**

Run: `"$USERPROFILE/.cargo/bin/rustc" --version` y `"$USERPROFILE/.cargo/bin/cargo" --version` (la ruta completa, porque el PATH de esta sesión puede no estar actualizado).
Expected: `rustc 1.88.0` o superior, host `x86_64-pc-windows-msvc` (`rustup show`).

- [ ] **Paso 3: Etiqueta local y rama**

```bash
git tag v0.1-docker
git switch -c feature/slice-9-binario-local
```
Expected: `git tag --list v0.1-docker` la muestra; `git branch --show-current` imprime `feature/slice-9-binario-local`. No se hace push.

---

### Tarea 1: Retirar la pila Docker y crear el esqueleto del dominio

**Files:**
- Delete: los listados en "Se eliminan (Tarea 1)".
- Modify: `Cargo.toml`, `src/lib.rs`, `src/main.rs`, `src/domain/mod.rs`, `src/services/mod.rs`, `src/infrastructure/mod.rs`, `.gitignore`
- Create: `src/domain/{models,error,ports}.rs`, `src/services/{chunking,lexical}.rs`, `src/cli.rs` (vacío salvo `pub fn run() -> Result<(), MemoryError> { Ok(()) }`)
- Delete: `src/services/memory_service.rs` (se reescribe en la Tarea 3), `src/mcp/*` (se reescribe en la Tarea 5)

**Interfaces:**
- Produces:
  - `pub struct Memory { pub id: String, pub project_id: String, pub content: String, pub metadata: serde_json::Value, pub created_at: String }` (`Serialize`, `Deserialize`, `Clone`, `Debug`, `PartialEq`; `created_at` en RFC 3339 UTC).
  - `pub struct SearchHit { #[serde(flatten)] pub memory: Memory, pub score: f64 }` (`Serialize`, `Clone`, `Debug`).
  - `#[derive(Debug, Clone, PartialEq)] pub enum MemoryError { InvalidInput(String), ProjectUnresolved, ModelsMissing, ModelMismatch { stored: String, expected: String }, Model(String), Storage(String), Config(String) }` con `Display` e `impl std::error::Error`. Textos exactos de `Display`: `ProjectUnresolved` → `no se pudo deducir project_id: pásalo explícitamente con el nombre del repositorio`; `ModelsMissing` → el de Global Constraints; `ModelMismatch` → `la base de datos se creó con el modelo {stored} y este binario usa {expected}; borra memory.db o usa la versión anterior`.
  - `pub trait Embedder { fn model_id(&self) -> &str; fn dimension(&self) -> usize; fn embed_passages(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, MemoryError>; fn embed_query(&self, text: &str) -> Result<Vec<f32>, MemoryError>; }` — vectores normalizados (norma 1).
  - `pub trait Reranker { fn rerank(&self, query: &str, documents: &[String]) -> Result<Vec<f32>, MemoryError>; }` — un score por documento, mismo orden, en [0, 1], mayor = más relevante.
  - `pub fn split_into_chunks(content: &str) -> Vec<String>` en `services/chunking.rs`.
  - `pub fn clean_lexical_query(query: &str) -> String` en `services/lexical.rs` (portado tal cual de `src/infrastructure/database.rs`).

- [ ] **Paso 1: Borrar archivos y reescribir `Cargo.toml`**

`[package] name = "memory-tool"`, `edition = "2021"`, `rust-version = "1.88"`; `[lib] name = "memory_tool"`; `[[bin]] name = "memory-tool" path = "src/main.rs"`. Dependencias: `rusqlite = { version = "0.37", features = ["bundled"] }` (o la última estable), `fastembed = "8"`, `serde` (derive), `serde_json`, `uuid` (`v4`), `chrono` (`clock`, `serde`), `clap` (`derive`), `toml_edit`, `dirs`, `which`. Dev: `tempfile`. Añadir `/target/` ya está en `.gitignore`; nada más.

- [ ] **Paso 2: Escribir los tests del fragmentador en `src/services/chunking.rs`**

Portar como `#[cfg(test)]` el comportamiento actual de `split_into_chunks` (`src/services/memory_service.rs` en `v0.1-docker`) y añadir:
- `short_text_is_single_chunk`: `"Usamos SQS."` → `vec!["Usamos SQS."]`.
- `paragraphs_become_chunks`: dos párrafos de ≥ 80 caracteres separados por `\n\n` → 2 chunks.
- `short_trailing_paragraph_is_merged`: último párrafo < 80 caracteres se une al anterior.
- `long_paragraph_split_by_sentences`: párrafo de 900 caracteres con `. ` → todos los chunks ≤ 400 caracteres.
- `splits_long_text_without_periods` (Review Focus 5): 3000 caracteres de palabras sin `.` → todos los chunks ≤ 400 caracteres, ninguno vacío, y concatenados (quitando espacios) reproducen el texto.
- `crlf_is_normalized`: `"a…\r\n\r\nb…"` se comporta igual que con `\n\n`.

Diferencia con el original: el original devuelve 1 elemento para un texto corto y el servicio decidía no crear hijos; ahora **toda** memoria tiene ≥ 1 chunk, así que `split_into_chunks` de un texto no vacío nunca devuelve un vector vacío.

- [ ] **Paso 3: Ejecutar y ver fallar**

Run: `cargo test --lib chunking`
Expected: FAIL (función no definida o `splits_long_text_without_periods` falla).

- [ ] **Paso 4: Implementar `split_into_chunks`**

Lógica original más: un trozo de > 400 caracteres que no se puede partir por `. ` se parte en el último espacio antes del carácter 400 (o duro en 400 si no hay espacio). Contar caracteres con `chars()`, no bytes.

- [ ] **Paso 5: Tests de `clean_lexical_query` y tipos del dominio**

En `services/lexical.rs`: `removes_spanish_stopwords` (`"¿Cuál es el límite del webhook?"` → no contiene `cuál` ni `del`), `keeps_error_codes` (`"ERR_PG_LOCK_9042"` → igual), `all_stopwords_falls_back_to_input`. En `domain/error.rs`: `models_missing_message_is_exact` compara el `Display` con el texto de Global Constraints.

- [ ] **Paso 6: Ejecutar y ver pasar**

Run: `cargo test` y `cargo clippy --all-targets -- -D warnings`
Expected: todo PASS, sin warnings. `cargo build` produce `target/debug/memory-tool.exe`.

- [ ] **Paso 7: Commit**

```bash
git add -A
git commit -m "refactor!: remove docker stack and add local-first domain skeleton"
```

---

### Tarea 2: Almacén SQLite

**Files:**
- Create: `src/infrastructure/paths.rs`, `src/infrastructure/store.rs`, `src/services/metadata.rs`, `tests/store.rs`, `tests/common/mod.rs`
- Modify: `src/services/lexical.rs` (añade `fts_match_expression`)

**Interfaces:**
- Consumes: `Memory`, `MemoryError` (Tarea 1).
- Produces:
  - `paths.rs`: `pub fn data_dir() -> Result<PathBuf, MemoryError>`, `pub fn db_path(data_dir: &Path) -> PathBuf` (`memory.db`), `pub fn models_dir(data_dir: &Path) -> PathBuf` (`models`).
  - `pub struct ChunkRow { pub chunk_id: i64, pub memory_id: String, pub text: String, pub embedding: Vec<f32>, pub metadata: Value, pub created_at: String }`
  - `impl Store`:
    - `pub fn open(path: &Path, embedding_model: &str, dimension: usize) -> Result<Store, MemoryError>`
    - `pub fn schema_version(&self) -> Result<i64, MemoryError>`
    - `pub fn stored_model(&self) -> Result<Option<String>, MemoryError>`
    - `pub fn insert_memory(&mut self, memory: &Memory, chunks: &[(String, Vec<f32>)]) -> Result<(), MemoryError>`
    - `pub fn delete_memory(&mut self, id: &str) -> Result<bool, MemoryError>`
    - `pub fn project_chunks(&self, project_id: &str) -> Result<Vec<ChunkRow>, MemoryError>`
    - `pub fn lexical_search(&self, project_id: &str, match_expr: &str, limit: usize) -> Result<Vec<i64>, MemoryError>` (ids de chunk, mejor primero)
    - `pub fn chunks_by_ids(&self, ids: &[i64]) -> Result<Vec<ChunkRow>, MemoryError>`
    - `pub fn memories_by_ids(&self, ids: &[String]) -> Result<Vec<Memory>, MemoryError>`
  - `pub fn json_contains(haystack: &Value, needle: &Value) -> bool` en `services/metadata.rs`.
  - `pub fn fts_match_expression(cleaned_query: &str) -> Option<String>` en `services/lexical.rs`.

- [ ] **Paso 1: Tests de `json_contains` (unitarios en `metadata.rs`)**

- `{"env":"prod","topic":"x"}` contiene `{"env":"prod"}` → true; contiene `{"env":"staging"}` → false; contiene `{}` → true.
- Anidado: `{"a":{"b":1,"c":2}}` contiene `{"a":{"b":1}}` → true.
- Arrays y escalares por igualdad: `{"tags":["a","b"]}` contiene `{"tags":["a","b"]}` → true, `{"tags":["a"]}` → false.
- Clave ausente → false.

- [ ] **Paso 2: Tests de `fts_match_expression` (unitarios en `lexical.rs`)**

- `fts_query_escapes_operators` (Review Focus 3): `"foo\" OR * (bar:"` → cada término va entre comillas dobles con las comillas internas duplicadas y unidos por ` OR `; el resultado no contiene `*`, `(` ni `:` fuera de comillas.
- `"cola pagos"` → `Some("\"cola\" OR \"pagos\"")`.
- Cadena vacía o solo símbolos → `None`.

- [ ] **Paso 3: Tests de `Store` en `tests/store.rs`**

`tests/common/mod.rs` expone `fn temp_store(model: &str, dim: usize) -> Result<(tempfile::TempDir, Store), TestError>` y `fn memory(project: &str, content: &str, metadata: Value) -> Memory` (UUID nuevo, `created_at` = ahora).

- `open_creates_schema_and_records_model`: `schema_version()` = 1; `stored_model()` = `Some("test-hash")`; el archivo existe dentro de una carpeta que no existía (crea directorios).
- `reopen_with_other_model_fails`: abrir de nuevo con `"otro"` → `Err(MemoryError::ModelMismatch { stored: "test-hash", expected: "otro" })`.
- `insert_is_atomic`: insertar con un chunk cuyo embedding tiene dimensión distinta de la registrada → `Err(InvalidInput)` y `project_chunks` sigue vacío (ni memoria ni chunks).
- `project_chunks_isolated_by_project`: memorias en `A` y `B` → `project_chunks("A")` solo trae las de `A`, con `metadata` y `created_at` de su memoria.
- `lexical_search_finds_code`: chunk `"código ERR_PG_LOCK_9042 en facturas"` → `lexical_search("A", "\"ERR_PG_LOCK_9042\"", 5)` devuelve su id; en el proyecto `B` devuelve vacío.
- `lexical_ignores_accents`: chunk `"migración"` se encuentra con `"\"migracion\""`.
- `delete_removes_memory_chunks_and_fts`: tras `delete_memory` → `true`, y ni `project_chunks` ni `lexical_search` lo devuelven; borrar otra vez → `false`.
- `concurrent_writers_do_not_fail` (Review Focus 4): dos `Store::open` sobre el mismo archivo en dos hilos, 50 inserciones cada uno → todas `Ok`, 100 memorias al final.

- [ ] **Paso 4: Ejecutar y ver fallar**

Run: `cargo test --test store` y `cargo test --lib metadata lexical`
Expected: FAIL (tipos no definidos).

- [ ] **Paso 5: Implementar `paths.rs`, `json_contains`, `fts_match_expression` y `Store`**

- Al abrir: `PRAGMA journal_mode=WAL`, `PRAGMA busy_timeout=5000`, `PRAGMA foreign_keys=ON`; crear la carpeta padre.
- Migración 1 (aplicada si `user_version` = 0, en una transacción, y luego `user_version = 1`): tablas `memories` y `chunks` exactamente como en el spec, `meta(key TEXT PRIMARY KEY, value TEXT NOT NULL)`, índice `chunks(project_id)`, tabla virtual `chunks_fts` (`content='chunks'`, `content_rowid='id'`, `tokenize='unicode61 remove_diacritics 2'`) y triggers de inserción y borrado que la mantienen sincronizada.
- `meta`: claves `embedding_model` y `embedding_dimension`, escritas la primera vez; en aperturas siguientes, si `embedding_model` difiere → `ModelMismatch`.
- `insert_memory` valida la dimensión de cada embedding contra `embedding_dimension` antes de escribir y hace todo en una transacción `IMMEDIATE`.
- `delete_memory` borra explícitamente los chunks y luego la memoria en una transacción (no depender solo de la cascada para los triggers de FTS).
- Embeddings como BLOB de `f32` little-endian.
- `lexical_search` ordena por `bm25(chunks_fts)` ascendente.

- [ ] **Paso 6: Ejecutar y ver pasar**

Run: `cargo test` y `cargo clippy --all-targets -- -D warnings`
Expected: todo PASS.

- [ ] **Paso 7: Commit**

```bash
git add -A
git commit -m "feat(store): add sqlite store with fts5, model pinning and wal"
```

---

### Tarea 3: `MemoryService` (guardar, buscar, borrar)

**Files:**
- Create: `src/services/ranking.rs`, `src/services/memory_service.rs`, `tests/service.rs`
- Modify: `tests/common/mod.rs`

**Interfaces:**
- Consumes: `Store`, `ChunkRow`, `json_contains`, `split_into_chunks`, `clean_lexical_query`, `fts_match_expression`, `Embedder`, `Reranker` (Tareas 1–2).
- Produces:
  - `pub struct SearchConfig { pub min_cosine: f32, pub min_rerank_score: f32, pub recency_weight_rerank: f64, pub recency_weight_rrf: f64, pub recency_half_life_days: f64 }` con `Default` (valores iniciales: `0.80`, `0.20`, `0.05`, `0.002`, `30.0`; se calibran en la Tarea 9).
  - `ranking.rs`: `pub const RRF_K: f64 = 60.0;` `pub fn rrf_fuse(rankings: &[&[i64]]) -> Vec<(i64, f64)>` (ids de chunk con score, mayor primero); `pub fn recency_decay(age_days: f64, half_life_days: f64) -> f64` (= `0.5^(age/half_life)`, 1.0 para edad ≤ 0).
  - `pub const MAX_LIMIT: usize = 50;`
  - `impl MemoryService`:
    - `pub fn new(store: Store, embedder: Box<dyn Embedder>, reranker: Option<Box<dyn Reranker>>, config: SearchConfig) -> Self`
    - `pub fn store(&mut self, project_id: &str, content: &str, metadata: Option<Value>) -> Result<Memory, MemoryError>`
    - `pub fn store_at(&mut self, project_id: &str, content: &str, metadata: Option<Value>, created_at: DateTime<Utc>) -> Result<Memory, MemoryError>` (solo para tests y benchmark; MCP no lo expone)
    - `pub fn search(&self, project_id: &str, query: &str, limit: usize, metadata: Option<&Value>) -> Result<Vec<SearchHit>, MemoryError>`
    - `pub fn delete(&mut self, id: &str) -> Result<bool, MemoryError>`
  - `tests/common/mod.rs`: `HashEmbedder` (`model_id` = `"test-hash"`, dimensión 64: minúsculas, tokens alfanuméricos, cada token suma 1.0 en `hash(token) % 64`, vector normalizado; vector cero → todo ceros salvo índice 0 = 1.0), `ScriptedReranker(HashMap<String, f32>)` (score por subcadena contenida en el documento, 0.5 por defecto, y registra los documentos recibidos en un `RefCell<Vec<String>>`), `FailingReranker` (siempre `Err(Model)`), `fn service(reranker: Option<Box<dyn Reranker>>) -> Result<(TempDir, MemoryService), TestError>` con `SearchConfig { min_cosine: 0.3, ..Default::default() }`.

- [ ] **Paso 1: Tests en `tests/service.rs`**

- `store_rejects_empty_inputs`: `project_id` o `content` vacíos o solo espacios → `InvalidInput`; metadata que no es objeto JSON → `InvalidInput`.
- `store_returns_memory_and_creates_chunks`: texto de 3 párrafos largos → `Memory` con `metadata` `{}` por defecto y `created_at` RFC 3339; la búsqueda por una frase del tercer párrafo lo devuelve.
- `search_isolates_projects`: mismo texto en `A` y `B` → buscar en `A` solo devuelve `project_id == "A"`.
- `search_filters_metadata`: `{"env":"prod"}` y `{"env":"staging"}` con texto parecido → filtro `{"env":"prod"}` excluye el de staging.
- `search_returns_parent_once`: memoria de varios párrafos donde dos chunks coinciden → aparece una vez, con `content` completo.
- `lexical_rescues_exact_code`: con `HashEmbedder` y `min_cosine: 0.99`, la consulta `"ERR_PG_LOCK_9042"` devuelve la memoria que lo contiene.
- `reranker_sees_matching_chunk`: memoria de 3 párrafos donde la consulta coincide con el tercero → el `ScriptedReranker` recibe el texto del tercer chunk, no el comienzo de la memoria.
- `reranker_filters_low_scores`: score 0.05 para el documento A y 0.9 para B → solo B.
- `reranker_failure_falls_back`: `FailingReranker` → `Ok` con resultados en orden RRF (no error).
- `recency_breaks_near_ties`: dos memorias casi idénticas, una con `store_at` hace 90 días → la reciente primero, con y sin re-ranker (scores iguales en el `ScriptedReranker`).
- `recency_does_not_beat_relevance`: memoria antigua con score 0.9 y reciente con 0.4 → la antigua primero.
- `limit_is_honored_above_five`: 12 memorias relevantes, `limit = 10` → 10 resultados (regresión del recorte a 5 del Slice 8).
- `limit_is_clamped`: `limit = 0` → `InvalidInput`; `limit = 500` → como mucho `MAX_LIMIT`.
- `delete_removes_from_search`: tras `delete` → `true` y ya no aparece; id inexistente → `false`.
- `search_with_fts_syntax_does_not_error` (Review Focus 3): consulta `"foo\" OR * (bar:"` → `Ok`.

- [ ] **Paso 2: Ejecutar y ver fallar**

Run: `cargo test --test service`
Expected: FAIL (tipos no definidos).

- [ ] **Paso 3: Implementar `ranking.rs` y `MemoryService`**

`store`: validar → `split_into_chunks` → `embed_passages` en un lote → `Store::insert_memory` (una transacción).

`search` (algoritmo fijado por el spec):
1. Validar; `limit` en `1..=MAX_LIMIT` (0 es error, mayor se recorta).
2. `embed_query`.
3. Vectorial: `project_chunks`, filtrar por `json_contains(metadata)`, coseno (producto escalar), quedarse con los de coseno ≥ `min_cosine`, ordenar, máximo 50.
4. Léxica: `fts_match_expression(clean_lexical_query(query))`; si es `Some`, `lexical_search(…, 50)` y filtrar por metadata.
5. `rrf_fuse([vectorial, léxica])`; agrupar por `memory_id` quedándose con el chunk de mejor score.
6. Candidatos: los `max(limit * 3, 10)` primeros.
7. Con re-ranker: `rerank(query, textos de esos chunks)`; descartar score < `min_rerank_score`; final = score + `recency_weight_rerank * recency_decay(edad)`. Si `rerank` falla: escribir el error en stderr y usar el camino sin re-ranker.
8. Sin re-ranker: final = RRF + `recency_weight_rrf * recency_decay(edad)`.
9. Ordenar por final, cortar en `limit`, cargar memorias con `memories_by_ids`, devolver `SearchHit { memory, score: final }`.

- [ ] **Paso 4: Ejecutar y ver pasar**

Run: `cargo test` y `cargo clippy --all-targets -- -D warnings`
Expected: todo PASS.

- [ ] **Paso 5: Commit**

```bash
git add -A
git commit -m "feat(search): hybrid rrf search with chunk reranking and recency in rust"
```

---

### Tarea 4: Resolución de `project_id`

**Files:**
- Create: `src/services/project.rs` (tests unitarios dentro)

**Interfaces:**
- Produces: `pub fn resolve_project(explicit: Option<&str>, env_value: Option<&str>, cwd: &Path) -> Result<String, MemoryError>`; `pub const PROJECT_ENV: &str = "MEMORY_TOOL_PROJECT";`

- [ ] **Paso 1: Tests**

- `explicit_wins`: `Some("x")`, env `Some("y")` → `"x"`.
- `explicit_blank_is_invalid`: `Some("  ")` → `InvalidInput("project_id must not be empty")`.
- `env_used_when_no_explicit`: `None`, `Some("y")` → `"y"`; env en blanco se ignora.
- `git_root_name_from_subfolder`: tempdir `mi-repo/.git/` (carpeta) y cwd `mi-repo/src/a` → `"mi-repo"`.
- `git_file_worktree_counts`: `.git` como archivo (worktree) también vale.
- `no_repo_is_error`: tempdir sin `.git` → `Err(ProjectUnresolved)` (nunca el nombre de la carpeta).

- [ ] **Paso 2: Ejecutar y ver fallar** — Run: `cargo test --lib project` — Expected: FAIL.

- [ ] **Paso 3: Implementar `resolve_project`** — recorre `cwd.ancestors()` buscando `.git` (archivo o carpeta); recorta espacios de todos los valores.

- [ ] **Paso 4: Ejecutar y ver pasar** — Run: `cargo test` — Expected: PASS.

- [ ] **Paso 5: Commit**

```bash
git add -A
git commit -m "feat(project): resolve project_id from argument, env or git root"
```

---

### Tarea 5: Servidor MCP síncrono

**Files:**
- Create: `src/mcp/mod.rs`, `src/mcp/tools.rs`
- Rewrite: `tests/mcp_server.rs` (partiendo de la versión de `v0.1-docker`)

**Interfaces:**
- Consumes: `MemoryService`, `resolve_project`, `PROJECT_ENV`, `MemoryError`.
- Produces:
  - `pub struct McpServer` con `pub fn new(service: Result<MemoryService, MemoryError>, cwd: PathBuf, env_project: Option<String>) -> Self`
  - `pub fn handle_message(&mut self, message: &str) -> Option<String>`
  - `pub fn run_stdio(server: McpServer, input: impl BufRead, output: impl Write) -> std::io::Result<()>`

- [ ] **Paso 1: Adaptar tests**

Conservar sin cambios de aserciones los tests de protocolo de `tests/mcp_server.rs` (`initialize` y negociación de versiones `2025-06-18`/`2025-03-26`/`2024-11-05`, `tools/list`, notificaciones sin respuesta, `-32700`, `-32600`, `-32601`, `-32602`), ahora síncronos y con un `McpServer` construido sobre `service(...)` de `tests/common`. Nuevos:
- `tools_list_has_three_tools`: nombres `memory_store`, `memory_search`, `memory_delete`; `project_id` **no** está en `required` de ninguno; `memory_delete` requiere `id`.
- `store_then_search_roundtrip`: `memory_store` con `project_id` explícito → `text` parsea a `{id, project_id, content, metadata, created_at}` sin `embedding`; `memory_search` → `text` parsea a `{"project_id": "...", "results": [...]}` con `score` en cada resultado y sin `embedding`. (Decisión de Claude frente al spec, que decía "lista": un objeto permite que el agente vea el `project_id` resuelto también cuando hay 0 resultados.)
- `project_resolved_from_git_root`: servidor con `cwd` dentro de un tempdir `repo-x/.git` y sin `project_id` en los argumentos → la respuesta lleva `project_id: "repo-x"`.
- `unresolved_project_is_tool_error`: `cwd` sin repositorio, sin env, sin argumento → `isError: true` con el texto de `ProjectUnresolved`.
- `service_error_is_tool_error_not_crash`: `McpServer::new(Err(MemoryError::ModelsMissing), …)` → `initialize` y `tools/list` responden normal; `tools/call` devuelve `isError: true` con el texto exacto de `ModelsMissing`.
- `delete_tool`: borra un id existente → `{"deleted": true}`; inexistente → `{"deleted": false}`.

- [ ] **Paso 2: Ejecutar y ver fallar** — Run: `cargo test --test mcp_server` — Expected: FAIL.

- [ ] **Paso 3: Implementar**

Portar `src/mcp/mod.rs` de `v0.1-docker` a síncrono. `instructions` de `initialize`: `"Long-term local memory. Use memory_search before answering questions about prior work in a project and memory_store to save durable facts, decisions and preferences. Always pass project_id with the repository name; it is only inferred from the git repository as a fallback."` Descripción de `project_id` en las tres herramientas: `"Repository or project name. Always pass it; if omitted it is inferred from the git repository the server runs in, and the call fails if that is not possible."` Las respuestas de herramienta van como `content: [{type: "text", text: <JSON>}]` con `isError`.

- [ ] **Paso 4: Ejecutar y ver pasar** — Run: `cargo test` y `cargo clippy --all-targets -- -D warnings` — Expected: PASS.

- [ ] **Paso 5: Commit**

```bash
git add -A
git commit -m "feat(mcp): synchronous stdio server with store, search and delete tools"
```

---

### Tarea 6: Modelos reales con fastembed

**Files:**
- Create: `src/infrastructure/models.rs`, `tests/models.rs` (todos `#[ignore]`)

**Interfaces:**
- Consumes: `Embedder`, `Reranker`, `MemoryError`.
- Produces:
  - `pub const EMBEDDING_MODEL_ID: &str = "intfloat/multilingual-e5-small"; pub const EMBEDDING_DIMENSION: usize = 384; pub const RERANKER_MODEL_ID: &str = "jinaai/jina-reranker-v2-base-multilingual";`
  - `pub struct FastEmbedder` — `pub fn new(models_dir: PathBuf, allow_download: bool) -> Self`; implementa `Embedder` (carga perezosa en `Mutex<Option<TextEmbedding>>`; antepone `passage: ` / `query: `).
  - `pub struct FastReranker` — `pub fn new(models_dir: PathBuf, allow_download: bool) -> Self`; implementa `Reranker` (carga perezosa; aplica sigmoide a los logits para devolver [0, 1]).
  - `pub fn models_present(models_dir: &Path) -> bool`
  - `pub fn download_models(models_dir: &Path) -> Result<(), MemoryError>` (con `with_show_download_progress(true)`, progreso a stderr)

- [ ] **Paso 1: Tests (`#[ignore]`, requieren red la primera vez)**

- `downloads_and_reports_present`: tempdir vacío → `models_present` false; `download_models` → `Ok`; `models_present` true.
- `embedding_has_expected_dimension_and_norm`: `embed_query("hola")` → longitud 384 y norma ≈ 1.0 (±1e-3).
- `paraphrase_is_closer_than_unrelated`: coseno(`"la cola de pagos usa SQS"`, `"¿qué cola usamos para pagos?"`) > coseno(primera, `"receta de lasaña"`).
- `reranker_prefers_answer`: para `"¿límite del webhook de Stripe?"`, el documento `"rate-limit del webhook de Stripe: 85 peticiones por segundo"` puntúa más que `"la cola de pagos usa SQS"`.
- `no_download_when_disallowed`: `FastEmbedder::new(tempdir vacío, false).embed_query("x")` → `Err(ModelsMissing)` y la carpeta sigue vacía.

- [ ] **Paso 2: Ejecutar y ver fallar** — Run: `cargo test --test models -- --ignored` — Expected: FAIL (tipos no definidos).

- [ ] **Paso 3: Implementar** — `TextInitOptions::new(EmbeddingModel::MultilingualE5Small).with_cache_dir(...)` y `RerankInitOptions::new(RerankerModel::JINARerankerV2BaseMultiligual)` (nombre exacto según el enum de fastembed 8). `models_present` comprueba que existen las carpetas de caché de hf-hub de ambos modelos con al menos un snapshot. Si `allow_download` es false y no están → `ModelsMissing` antes de llamar a fastembed.

- [ ] **Paso 4: Ejecutar y ver pasar** — Run: `cargo test --test models -- --ignored` — Expected: PASS.

- [ ] **Paso 5: Medir presupuesto**

Con un binario temporal o un test `#[ignore]` que cargue ambos modelos y haga una búsqueda, medir el pico de memoria (`(Get-Process -Id <pid>).PeakWorkingSet64` en PowerShell) y el tamaño de `models/` (`Get-ChildItem -Recurse | Measure-Object Length -Sum`). Anotar ambos números en el mensaje de commit. Si superan ~1 GB, aplicar la regla del spec ("Decisiones de quien construya"): probar `ParaphraseMLMiniLML12V2Q` para embeddings y/o `BGERerankerV2M3` o sin re-ranker, actualizar las constantes y repetir los pasos 4–5. La decisión final se valida en la Tarea 9.

- [ ] **Paso 6: Commit**

```bash
git add -A
git commit -m "feat(models): in-process fastembed embedder and cross-encoder reranker"
```

---

### Tarea 7: Configuración de agentes (`setup`)

**Files:**
- Create: `src/infrastructure/agents.rs`, `tests/agents.rs`

**Interfaces:**
- Produces:
  - `#[derive(Clone, Copy, Debug, clap::ValueEnum)] pub enum Agent { ClaudeCode, Codex, Kiro }` (nombres CLI `claude-code`, `codex`, `kiro`)
  - `pub fn merge_kiro_config(existing: Option<&str>, exe: &Path) -> Result<String, MemoryError>`
  - `pub fn merge_codex_config(existing: Option<&str>, exe: &Path) -> Result<String, MemoryError>`
  - `pub fn find_on_path(name: &str, path_var: &OsStr, cwd: &Path) -> Option<PathBuf>` (envoltura de `which::which_in`)
  - `pub enum SetupOutcome { Configured(String), ManualCommand(String) }`
  - `pub fn configure(agent: Agent, exe: &Path, home: &Path) -> Result<SetupOutcome, MemoryError>`
  - `pub enum AgentStatus { Configured, NotConfigured, PointsElsewhere(String), Unreadable(String) }`
  - `pub fn check(agent: Agent, exe: &Path, home: &Path) -> AgentStatus`

- [ ] **Paso 1: Verificar rutas y formatos actuales**

Leer la documentación vigente de Codex (`codex mcp add`, `~/.codex/config.toml`, tabla `[mcp_servers.<nombre>]` con `command` y `args`) y de Kiro (`~/.kiro/settings/mcp.json`, forma `{"mcpServers": {...}}`), y de Claude Code (`claude mcp add --scope user`, servidores de usuario en `~/.claude.json` → `mcpServers`). Si algo difiere de este plan, ajustar los tests del paso 2 a la documentación y anotarlo en el commit.

- [ ] **Paso 2: Tests en `tests/agents.rs`**

- `kiro_merge_into_empty`: `None` → JSON con `mcpServers["memory-tool"] = {"command": <exe>, "args": ["mcp"]}`.
- `kiro_merge_keeps_other_servers`: existente con `mcpServers.otro` y una clave de nivel superior extra → ambas siguen intactas.
- `kiro_merge_is_idempotent`: aplicar dos veces da el mismo texto.
- `kiro_invalid_json_is_refused`: `Some("{no json")` → `Err(Config(_))`.
- `codex_merge_keeps_comments_and_tables`: TOML con un comentario, `model = "x"` y `[mcp_servers.otro]` → se conservan; aparece `[mcp_servers.memory-tool]` con `command` y `args = ["mcp"]`; idempotente.
- `merge_preserves_exe_path_with_spaces` (Review Focus 2): `exe = C:\Users\DELL I7\.cargo\bin\memory-tool.exe` → al parsear el resultado (JSON y TOML), `command` es exactamente esa ruta.
- `finds_cmd_shim_on_path` (Review Focus 1, `#[cfg(windows)]`): tempdir con `claude.cmd` y `PATH` = ese tempdir → `find_on_path("claude", …)` devuelve la ruta a `claude.cmd`.
- `configure_kiro_writes_backup`: `home` temporal con `.kiro/settings/mcp.json` existente → tras `configure(Kiro, …)` existe `mcp.json.bak` con el contenido original y `check` → `Configured`.
- `check_detects_other_exe`: configuración apuntando a otra ruta → `PointsElsewhere(ruta)`.

- [ ] **Paso 3: Ejecutar y ver fallar** — Run: `cargo test --test agents` — Expected: FAIL.

- [ ] **Paso 4: Implementar**

- Kiro: leer, `merge_kiro_config`, guardar `.bak` si existía, escribir (crear carpetas).
- Codex: si `find_on_path("codex")` → ejecutar `codex mcp remove memory-tool` (ignorar fallo) y `codex mcp add memory-tool -- <exe> mcp`; si no, editar `~/.codex/config.toml` con `merge_codex_config` y `.bak`.
- Claude Code: si `find_on_path("claude")` → `claude mcp remove memory-tool --scope user` (ignorar fallo) y `claude mcp add --scope user memory-tool -- <exe> mcp`; si no → `ManualCommand` con ese comando, la ruta entre comillas.
- Los shims `.cmd`/`.bat` se ejecutan con `cmd /C <ruta> <args...>`; cada argumento se pasa por separado (nunca una cadena única).
- `check(ClaudeCode)` lee `~/.claude.json` → `mcpServers["memory-tool"].command`.

- [ ] **Paso 5: Ejecutar y ver pasar** — Run: `cargo test` y `cargo clippy --all-targets -- -D warnings` — Expected: PASS.

- [ ] **Paso 6: Commit**

```bash
git add -A
git commit -m "feat(setup): configure claude code, codex and kiro without clobbering"
```

---

### Tarea 8: CLI y `doctor`

**Files:**
- Modify: `src/cli.rs`, `src/main.rs`
- Create: `src/infrastructure/doctor.rs`, `tests/cli.rs`

**Interfaces:**
- Consumes: todo lo anterior.
- Produces:
  - Comandos: `memory-tool mcp`; `memory-tool setup <claude-code|codex|kiro>`; `memory-tool doctor`; `memory-tool store <TEXT> [--project P] [--metadata JSON]`; `memory-tool search <QUERY> [--project P] [--limit N]` (por defecto 10).
  - `pub fn build_service(data_dir: &Path, allow_download: bool) -> Result<MemoryService, MemoryError>` en `cli.rs` (abre `Store` con `EMBEDDING_MODEL_ID`/`EMBEDDING_DIMENSION`, crea `FastEmbedder`, `FastReranker` y `SearchConfig::default()`).
  - `pub struct Check { pub name: String, pub ok: bool, pub detail: String, pub fix: Option<String> }`; `pub fn run_checks(data_dir: &Path, exe: &Path, home: &Path, cwd: &Path) -> Vec<Check>` en `doctor.rs`.

- [ ] **Paso 1: Tests en `tests/cli.rs`** (usan `env!("CARGO_BIN_EXE_memory-tool")` y `MEMORY_TOOL_HOME` en un tempdir)

- `mcp_stdout_is_only_json_rpc`: adaptar `test_stdio_binary_answers_only_json_rpc` de `v0.1-docker` con `args(["mcp"])`: `initialize` + notificación + `tools/list` → exactamente 2 líneas en stdout, `tools[1].name == "memory_search"`. Funciona sin modelos descargados.
- `mcp_without_models_reports_setup`: `tools/call memory_store` con `project_id` → `isError: true` y el texto exacto de `ModelsMissing`; la carpeta `models/` sigue sin descargas.
- `search_cli_without_models_fails_cleanly`: `memory-tool search hola --project p` → código ≠ 0 y stderr contiene `memory-tool setup`.
- `doctor_reports_missing_models`: `memory-tool doctor` en un `MEMORY_TOOL_HOME` vacío → código ≠ 0; stdout menciona base de datos OK y modelos ausentes. (Con modelos presentes `doctor` no descarga; si faltan, los descarga solo con `doctor --download`. Decisión de Claude: así `doctor` es de solo lectura por defecto, como el de engram.)
- `help_lists_commands`: `--help` muestra `mcp`, `setup`, `doctor`, `store`, `search`.

- [ ] **Paso 2: Ejecutar y ver fallar** — Run: `cargo test --test cli` — Expected: FAIL.

- [ ] **Paso 3: Implementar**

- `mcp`: `build_service(…, false)` (el `Err` se pasa a `McpServer::new` sin abortar), `cwd` actual, `MEMORY_TOOL_PROJECT`, `run_stdio(stdin.lock(), stdout.lock())`.
- `setup <agente>`: `download_models(models_dir)` con progreso → `configure(agent, current_exe, home)` → imprimir dónde quedó configurado o el comando manual, y "reinicia el agente".
- `doctor [--download]`: imprime cada `Check` (`OK`/`FALLA`, detalle y arreglo). Comprueba: carpeta de datos escribible; base de datos abre, `schema_version`, FTS5 disponible, modelo registrado = `EMBEDDING_MODEL_ID`; modelos presentes y que cargan (embedding de dimensión 384); `check` de los tres agentes (no configurado no es fallo); `project_id` que se resolvería en el directorio actual.
- `store`/`search`: mismas reglas que MCP (`resolve_project`, sin descarga); imprimen JSON con formato legible.
- `main.rs`: errores a stderr con su `Display` y código de salida 1.

- [ ] **Paso 4: Ejecutar y ver pasar** — Run: `cargo test` y `cargo clippy --all-targets -- -D warnings` — Expected: PASS.

- [ ] **Paso 5: Prueba manual con modelos reales**

```powershell
$env:MEMORY_TOOL_HOME = "$env:TEMP\mt-manual"
cargo run -- doctor --download
cargo run -- store "La cola de pagos usa AWS SQS FIFO" --project prueba
cargo run -- search "¿qué cola usamos para pagos?" --project prueba
```
Expected: `doctor` termina con todo OK; `search` devuelve la memoria guardada.

- [ ] **Paso 6: Commit**

```bash
git add -A
git commit -m "feat(cli): add mcp, setup, doctor, store and search commands"
```

---

### Tarea 9: Benchmark de calidad y calibración

**Files:**
- Create: `tests/benchmark.rs` (un test `#[ignore]` por escenario, más un corpus compartido)
- Modify: `src/services/ranking.rs` (valores de `SearchConfig::default()`), posiblemente `src/cli.rs` (re-ranker sí/no)

**Interfaces:**
- Consumes: `MemoryService::store_at`, `build_service` o `FastEmbedder`/`FastReranker` sobre `paths::models_dir(&data_dir()?)` (modelos ya descargados) con la base de datos en un tempdir.

- [ ] **Paso 1: Portar el corpus y los 8 escenarios**

Copiar literalmente los 8 documentos de `scripts/benchmark_rag.ps1` (contenido y metadata; `proyecto-intruso` para el sexto; el séptimo con `store_at` de hace 90 días) y las 8 consultas con sus aserciones:
1. `"¿Qué tecnología usamos para la cola de pagos en producción?"`, `limit 1` → el primero contiene `AWS SQS FIFO`.
2. Misma consulta, `limit 5` → ≥ 1 resultado y ninguno contiene `descartamos usar Kafka`.
3. `"¿Cuál es el límite de peticiones por segundo del webhook de Stripe?"`, `limit 3`, metadata `{"env":"prod"}` → el primero contiene `85 peticiones por segundo` y `Reporte Post-Mortem`; el post-mortem aparece una sola vez.
4. `"ERR_PG_LOCK_9042"`, `limit 1` → exactamente 1 resultado que lo contiene.
5. `"webhook de Stripe peticiones por segundo"`, `limit 5`, `{"env":"prod"}` → ≥ 1 resultado; ninguno contiene `9999` ni `5000`; todos `project_id == "benchmark-rag"`.
6. `"¿Cada cuántas horas se ejecutan los respaldos automáticos de PostgreSQL hacia S3?"`, `limit 2` → el primero contiene `cada 6 horas`.
7. `"¿Cómo se prepara una lasaña boloñesa tradicional al horno?"`, `limit 5` → 0 resultados.
8. `"¿Cómo compilar un kernel de Linux para Raspberry Pi en arquitectura ARM64?"`, `limit 5` → 0 resultados.

Cada escenario imprime (stderr) los resultados con su score para calibrar.

- [ ] **Paso 2: Ejecutar con re-ranker**

Run: `cargo test --release --test benchmark -- --ignored --nocapture`
Expected: inicialmente puede fallar; registrar qué escenarios fallan y los scores.

- [ ] **Paso 3: Calibrar `SearchConfig::default()`**

Ajustar `min_cosine`, `min_rerank_score` y los pesos de recencia hasta que pasen los 8, sin tocar el algoritmo. Repetir el paso 2 hasta PASS. Mantener verdes los tests de la Tarea 3 (usan su propia config).

- [ ] **Paso 4 (condicional): Decisiones descartadas**

Solo si los escenarios 1 o 2 no pasan con ningún umbral razonable: portar `is_discarded_decision` de `v0.1-docker` (`src/services/memory_service.rs`) a `ranking.rs` como penalización que pone el score final por debajo de `min_rerank_score` cuando el contenido contiene un marcador de negación y la consulta no; añadir antes un test en `tests/service.rs` (`discarded_decision_is_filtered`) y anotar en el commit por qué hizo falta. Si pasan, este paso no se hace.

- [ ] **Paso 5: ¿Hace falta el re-ranker?**

Ejecutar el benchmark con `reranker: None` (variable de prueba o parámetro del helper del test). Si los 8 pasan sin re-ranker y con margen, quitar el re-ranker del binario: `build_service` pasa `None`, `download_models`/`models_present` dejan de incluir `RERANKER_MODEL_ID`, y `FastReranker` se borra (el trait `Reranker` se queda para tests). Si no pasan, se queda. Anotar la decisión y los números (escenarios, RAM, descarga) en el commit.

- [ ] **Paso 6: Verificación completa**

Run: `cargo test` (rápidos) y `cargo test --release -- --ignored` (modelos y benchmark)
Expected: todo PASS.

- [ ] **Paso 7: Commit**

```bash
git add -A
git commit -m "test(benchmark): port 8-scenario rag benchmark and calibrate thresholds"
```

---

### Tarea 10: Distribución, documentación y prueba de punta a punta

**Files:**
- Create: `README.md`, configuración de `dist` (`dist-workspace.toml` o `[workspace.metadata.dist]` en `Cargo.toml`), `.github/workflows/release.yml` (generado)
- Modify: `AGENT.md`, `BACKLOG.md`
- Delete: `scripts/benchmark_rag.ps1`, `docs/agent-integration.md`

- [ ] **Paso 1: Configurar `dist`**

Run: `cargo install cargo-dist --locked` y `dist init --yes` con targets `x86_64-pc-windows-msvc`, `aarch64-apple-darwin`, `x86_64-unknown-linux-gnu` e instaladores `powershell` y `shell`.
Verify: `dist plan` lista los 3 binarios y los artefactos `memory-tool-installer.ps1` y `memory-tool-installer.sh`. No se crea ninguna etiqueta.

- [ ] **Paso 2: El ejecutable no depende de DLLs sueltas**

Run: `cargo build --release`, copiar solo `target/release/memory-tool.exe` a una carpeta temporal vacía y ejecutar desde ahí `.\memory-tool.exe doctor` con `MEMORY_TOOL_HOME` apuntando a los datos de la Tarea 8.
Expected: arranca y `doctor` pasa; ningún error de `onnxruntime.dll`. Si falla, parar e informar: es un anti-objetivo del spec y requiere decisión.

- [ ] **Paso 3: Documentación**

- `README.md`: qué es (memoria local para agentes, sin Docker); instalación en 2 comandos (instalador de Releases + `memory-tool setup <agente>`), con la nota de que el instalador requiere una release publicada y el repositorio público, y la alternativa `cargo install --git https://github.com/jacques234/memory-tool` mientras tanto; agentes soportados; dónde están los datos y `MEMORY_TOOL_HOME`; `project_id` y `MEMORY_TOOL_PROJECT`; `doctor`; desinstalar (borrar el binario y `~/.memory-tool`).
- `AGENT.md`: stack nuevo (rusqlite, fastembed, clap; sin Axum/sqlx/Ollama/Docker), estructura de módulos de este plan, rama actual.
- `BACKLOG.md`: Slice 9 con sus puntos marcados `[x]` al terminar.

- [ ] **Paso 4: Prueba de punta a punta con Claude Code**

Run: `.\target\release\memory-tool.exe setup claude-code` y luego `claude mcp list`.
Expected: `memory-tool` aparece conectado. Pedir al usuario que abra una sesión nueva de Claude Code en este repositorio y pida guardar y luego buscar una memoria; confirmar con `memory-tool search … --project memory-tool`.

- [ ] **Paso 5: Calidad final**

Run: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, `cargo test --release -- --ignored`
Expected: todo limpio y PASS.

- [ ] **Paso 6: Commit**

```bash
git add -A
git commit -m "chore(release): add dist installers, readme and slice 9 docs"
```

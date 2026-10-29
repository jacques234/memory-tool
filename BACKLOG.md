# Backlog: Vector Memory Agent API

> Estado actual: Git inicializado, rama `feature/slice-0-infraestructura`. Slice 0 completado y verificado; Slice 1 pendiente.

## Slice 0: Infraestructura y Entorno

- [x] Crear `docker-compose.yml` con servicios: postgres (pgvector), ollama, memory_api.
- [x] Configurar variables de entorno y mapeo de volúmenes.
- [x] Escribir migración inicial `001_init.sql` (CREATE EXTENSION vector; CREATE TABLE agent_memory con `project_id` e índices).
- [x] Levantar contenedores y verificar conexión manual a BD y a Ollama (descargar modelo `nomic-embed-text`).

## Slice 1: Cliente Ollama (Rust)

- [ ] Configurar `Cargo.toml` con `reqwest`, `tokio`, `serde`, `serde_json`.
- [ ] Escribir test fallido: `test_generate_embedding_returns_vector`.
- [ ] Implementar función `generate_embedding(text: &str) -> Result<Vec<f32>, Error>`.
- [ ] Pasar el test conectando a la API real/mock de Ollama.

## Slice 2: Capa de Persistencia Base (Vectores Crudos)

- [ ] Añadir `sqlx` (con features postgres, uuid, json) al `Cargo.toml`.
- [ ] Crear los modelos de dominio base (`MemoryRecord`).
- [ ] Implementar `store_memory` (inserción básica).
- [ ] Implementar `search_similar` (solo búsqueda por vector `<=>`).
- [ ] Hacer que los tests pasen contra una BD de prueba local (sin filtrar proyectos aún).

## Slice 3: Persistencia Avanzada (Namespaces por Proyecto)

- [ ] Escribir test fallido: `test_search_filters_by_project_id` (debe recuperar vectores de 'proyecto-A' e ignorar los más cercanos si son de 'proyecto-B').
- [ ] Modificar `store_memory` para requerir el parámetro `project_id`.
- [ ] Modificar `search_similar` para incluir la cláusula `WHERE project_id = $1` antes del cálculo de distancia vectorial.
- [ ] Implementar filtrado opcional por claves dentro de la columna `JSONB` `metadata`.

## Slice 4: Orquestación y API (Axum)

- [ ] Añadir `axum` y configurar el enrutador principal y estructura de capas (`routes/`, `services/`, `infrastructure/`).
- [ ] Crear `AppState` para compartir el pool de `sqlx` y el cliente HTTP.
- [ ] Implementar handler `POST /memory/store` validando que `project_id` exista.
- [ ] Implementar handler `POST /memory/search`.
- [ ] Escribir tests HTTP (mockeando Ollama).

## Slice 5: Adaptador de Agentes (MCP / CLI)

- [ ] Generar archivo `openapi.json` o manifiesto MCP.
- [ ] Documentar el payload exacto de entrada y salida para configuración de herramientas en Claude, Cursor o Kiro.

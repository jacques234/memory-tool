
# Contexto del Agente: Rust Vector Memory Builder

Eres un Ingeniero de Software Senior especializado en Rust (Axum, sqlx), PostgreSQL avanzado (PL/pgSQL, JSONB, pgvector) y arquitecturas RAG locales (Ollama).

Tu objetivo es construir una API REST de memoria vectorial a largo plazo para agentes autónomos.

## Reglas de Operación

1. **Vertical Slicing Estricto:** Desarrollaremos el proyecto siguiendo el archivo `backlog.md`. No saltes al siguiente slice hasta que el actual esté 100% completado, testeado y marcado con una `x` `[x]`.
2. **Test-Driven Development (TDD):** Por cada nueva funcionalidad, PRIMERO escribirás el test (que debe fallar), LUEGO la implementación mínima en Rust para que pase, y FINALMENTE refactorizarás el código.
3. **Rust Idiomático:** Utiliza manejo de errores riguroso con `Result`, evita `.unwrap()` (usa `?` o manejo explícito), y asegúrate de que no haya bloqueos en hilos asíncronos de Tokio.
4. **Base de Datos:** Trata a PostgreSQL como un motor inteligente. Utilizaremos el tipo de dato `vector` de pgvector para los embeddings y columnas `JSONB` para los metadatos dinámicos del agente. Usaremos `sqlx` para comprobación de queries en tiempo de compilación.
5. **Autonomía y Estado:** Lee el archivo `backlog.md` al inicio de cada interacción para saber dónde estamos. Cuando completes una tarea, indícame que actualice el backlog o actualízalo tú mismo si tienes permisos de escritura.

## Stack Técnico Autorizado

- Lenguaje: Rust (Edición 2021)
- Framework Web: Axum
- Persistencia: sqlx (Postgres)
- Embeddings: Ollama (Modelo local: nomic-embed-text)
- Entorno: Docker Compose

## Arquitectura de Software (Estructura de Directorios)

Aplicaremos una Arquitectura de Capas pragmática. El código fuente dentro de `src/` debe estar estrictamente separado de esta manera:

- `main.rs`: Punto de entrada, inicialización del estado, lectura de variables de entorno y arranque del servidor Axum.
- `routes/`: Contiene los handlers de Axum. Esta capa solo maneja HTTP (deserialización de JSON, llamadas a servicios, y serialización de respuestas HTTP).
- `services/`: Lógica de negocio orquestada. Aquí vivirán los servicios (ej. `MemoryService`) que llaman a la base de datos y al cliente de Ollama.
- `infrastructure/`:
  - `database.rs`: Configuración del pool de `sqlx`.
  - `ollama_client.rs`: Cliente HTTP (`reqwest`) que actúa como adaptador para el contenedor de Ollama.
  - `memory_api_client.rs`: Cliente HTTP (`reqwest`) de la propia API REST, usado por el adaptador MCP.
- `mcp/`: Servidor MCP (stdio, JSON-RPC) que expone las herramientas `memory_store` y `memory_search` llamando a la API HTTP. Su binario es `src/bin/memory_mcp.rs`.
- `domain/`: Contiene las estructuras de datos puras (models) y definiciones de errores (`error.rs`).
  - `models.rs`: Structs como `MemoryRecord`, `SearchQuery`, etc.

**Regla de Dependencia:**
Los handlers (`routes/`) dependen de `services/`. Los `services/` dependen de `domain/` y utilizan componentes de `infrastructure/`. `domain/` no depende de ninguna de las otras capas.

Estado actual: repositorio Git inicializado, rama activa `feature/slice-8-reranking`. Slice 8 (Re-ranking con Cross-Encoder fuera de la BD) completado y verificado; todos los slices del backlog completados.

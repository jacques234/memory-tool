# Slice 0: Infrastructure and Environment

## Intent

Prepare the local Docker environment required by the vector memory API without implementing behavior assigned to later slices.

## Goals

- Define `postgres` with pgvector, `ollama`, and a Rust development container named `memory_api` in Docker Compose.
- Configure environment variables, persistent volumes, service dependencies, and health checks.
- Create the initial `agent_memory` table with `project_id`, vector and JSONB columns, and supporting indexes.
- Verify PostgreSQL connectivity, the initial schema, Ollama connectivity, and the `nomic-embed-text` model.

## Non-goals

- No Rust application, Cargo manifest, API routes, or Ollama client implementation.
- No production deployment or production credential management.
- No tasks from Slices 1-5.

## Constraints

- Follow the existing vertical slicing and authorized stack in `AGENT.md`.
- Do not commit secrets; provide an `.env.example` and ignore local `.env` files.
- Preserve the currently requested development-container approach for `memory_api`.

## Approaches

1. **Rust development container (selected):** `memory_api` mounts the repository and remains available for later compilation. It does not run an API yet. This completes Slice 0 without anticipating later implementation.
2. **Minimal Rust binary:** build and run a small application now. Rejected because it introduces application behavior before the slices that define it.

## Planned files

- `docker-compose.yml`: services, environment, ports, volumes, dependencies, and health checks.
- `.env.example`: documented local development defaults.
- `.gitignore`: local environment and Rust build artifacts.
- `migrations/001_init.sql`: pgvector extension, `agent_memory`, and indexes.

## Verification

- Validate the Compose configuration.
- Start the services and inspect their health.
- Confirm the extension, table, and indexes from PostgreSQL.
- Pull `nomic-embed-text` and confirm Ollama returns a finite 768-dimension embedding from `/api/embed`.
- Confirm PostgreSQL and Ollama ports are bound only to `127.0.0.1`.
- Mark Slice 0 tasks complete only after their corresponding checks pass.

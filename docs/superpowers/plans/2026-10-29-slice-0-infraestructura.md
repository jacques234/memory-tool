# Slice 0 Infrastructure Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Provide a verified local PostgreSQL/pgvector, Ollama, and Rust development environment without implementing later API behavior.

**Architecture:** Docker Compose orchestrates three services. PostgreSQL initializes its schema from a read-only migration mount, Ollama persists models in a named volume, and `memory_api` remains a Rust development container until later slices add application code.

**Tech Stack:** Docker Compose, PostgreSQL 17 with pgvector, Ollama, Rust 1.x, SQL.

**Spec:** `docs/superpowers/specs/2026-10-29-slice-0-infraestructura-design.md`

## Global Constraints

- Do not implement Cargo manifests, Rust application code, API routes, or Ollama clients.
- Do not commit secrets or local `.env` files.
- Use the selected development-container approach for `memory_api`.
- Mark backlog tasks complete only after their corresponding runtime checks pass.
- Do not create Git commits unless the user explicitly requests them.
- No automated test files are added because the project has no test suite yet; use the exact failing and passing infrastructure checks below.

## Review Focus

- Missing local configuration: the example environment must produce a valid Compose model without requiring a real `.env` file.
- Replayed initialization: migration objects must use idempotent creation so rerunning the SQL does not fail.
- Incorrect vector dimensions: `agent_memory.embedding` must be `vector(768)` for `nomic-embed-text`.
- Unavailable service dependencies: PostgreSQL and Ollama must be healthy before dependent verification proceeds.
- Missing embedding model: `nomic-embed-text` must appear in Ollama's installed model list before Slice 0 is marked complete.

---

### Task 1: Compose and Environment Configuration

**Files:**
- Create: `docker-compose.yml`
- Create: `.env.example`
- Create: `.gitignore`

**Interfaces:**
- Consumes: existing authorized Docker Compose stack.
- Produces: services `postgres`, `ollama`, and `memory_api`; named volumes `postgres_data` and `ollama_data`; migration mount `./migrations:/docker-entrypoint-initdb.d:ro`.

- [ ] **Step 1: Run the failing configuration check**

Run: `docker compose config -q`
Expected: FAIL because no Compose configuration exists.

- [ ] **Step 2: Implement the Compose and environment files**

Define `postgres` using `pgvector/pgvector:pg17`, `ollama` using `ollama/ollama:latest`, and `memory_api` using `rust:1-bookworm` with the repository mounted at `/app` and a non-terminating development command. Configure default local credentials `memory`/`memory`, database `memory`, host ports `55432` and `11434` bound to `127.0.0.1`, PostgreSQL and Ollama health checks, persistent named volumes, and `DATABASE_URL` plus `OLLAMA_HOST` for `memory_api`. Ignore `.env` and Rust build artifacts.

- [ ] **Step 3: Validate the example configuration**

Run: `docker compose --env-file .env.example config -q`
Expected: PASS with exit code 0 and no output.

### Task 2: Initial Database Migration

**Files:**
- Create: `migrations/001_init.sql`

**Interfaces:**
- Consumes: PostgreSQL service and migration mount from Task 1.
- Produces: `agent_memory` with `id UUID PRIMARY KEY DEFAULT gen_random_uuid()`, `project_id TEXT NOT NULL`, `content TEXT NOT NULL`, `embedding vector(768) NOT NULL`, `metadata JSONB NOT NULL DEFAULT '{}'::jsonb`, and `created_at TIMESTAMPTZ NOT NULL DEFAULT now()`; indexes for `project_id`, `metadata`, and cosine vector search.

- [ ] **Step 1: Run the failing migration check**

Run: `test -f migrations/001_init.sql`
Expected: FAIL with exit code 1.

- [ ] **Step 2: Implement the idempotent migration**

Create the `vector` extension, the table with the exact interface above, and indexes named `agent_memory_project_id_idx`, `agent_memory_metadata_idx`, and `agent_memory_embedding_idx`. Use a GIN index for JSONB and HNSW with `vector_cosine_ops` for embeddings; all creation statements must be idempotent.

- [ ] **Step 3: Start PostgreSQL and verify the initialized schema**

Run: `docker compose up -d --wait postgres`
Expected: PASS and the `postgres` container reports healthy.

Run: `docker compose exec -T postgres psql -U memory -d memory -v ON_ERROR_STOP=1 -c "SELECT extname FROM pg_extension WHERE extname = 'vector';" -c "SELECT format_type(atttypid, atttypmod) FROM pg_attribute WHERE attrelid = 'agent_memory'::regclass AND attname = 'embedding';" -c "SELECT indexname FROM pg_indexes WHERE tablename = 'agent_memory' ORDER BY indexname;"`
Expected: the query results include `vector`, `vector(768)`, and all three indexes.

- [ ] **Step 4: Verify migration replay is harmless**

Run: `docker compose exec -T postgres psql -U memory -d memory -v ON_ERROR_STOP=1 < migrations/001_init.sql`
Expected: PASS with no errors.

### Task 3: Runtime Verification and Backlog Completion

**Files:**
- Modify: `BACKLOG.md`
- Modify: `AGENT.md`

**Interfaces:**
- Consumes: all services and the migration from Tasks 1-2.
- Produces: verified Slice 0 status and Slice 1 as the next pending unit.

- [ ] **Step 1: Start and inspect the complete environment**

Run: `docker compose up -d --wait`
Expected: all long-running services start; PostgreSQL and Ollama report healthy.

Run: `docker compose exec -T memory_api rustc --version`
Expected: PASS and print the installed Rust compiler version.

- [ ] **Step 2: Install and verify the embedding model**

Run: `docker compose exec -T ollama ollama pull nomic-embed-text`
Expected: PASS after downloading the model.

Run: `docker compose exec -T ollama ollama list`
Expected: output contains `nomic-embed-text`.

Run: use `ctx_execute` to POST `{"model":"nomic-embed-text","input":"Slice 0 embedding verification"}` to `http://127.0.0.1:11434/api/embed` and assert that `embeddings[0]` contains exactly 768 finite numbers.
Expected: PASS with a 768-dimension embedding.

- [ ] **Step 3: Recheck PostgreSQL and Ollama connectivity**

Run: `docker compose exec -T postgres pg_isready -U memory -d memory`
Expected: `accepting connections`.

Run: `docker compose exec -T ollama ollama list`
Expected: PASS, proving the Ollama API responds inside its container.

- [ ] **Step 4: Update project status only after all checks pass**

Mark the four Slice 0 tasks `[x]` in `BACKLOG.md`, replace its current-status line with Slice 0 completed and Slice 1 pending, and make the same current-state update in `AGENT.md`. Do not mark any later task complete.

- [ ] **Step 5: Perform final structural and workspace checks**

Run: `docker compose ps`
Expected: all three services are present and running.

Run: `git status --short`
Expected: only intended project files are untracked or modified; no runtime cache, model, secret, or scratch file appears in the workspace.

CREATE EXTENSION IF NOT EXISTS vector;

CREATE TABLE IF NOT EXISTS agent_memory (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id TEXT NOT NULL,
    content TEXT NOT NULL,
    embedding vector(768) NOT NULL,
    metadata JSONB NOT NULL DEFAULT '{}'::jsonb,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS agent_memory_project_id_idx
    ON agent_memory (project_id);

CREATE INDEX IF NOT EXISTS agent_memory_metadata_idx
    ON agent_memory USING GIN (metadata);

CREATE INDEX IF NOT EXISTS agent_memory_embedding_idx
    ON agent_memory USING HNSW (embedding vector_cosine_ops);

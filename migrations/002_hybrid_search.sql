CREATE INDEX IF NOT EXISTS agent_memory_content_tsv_idx
    ON agent_memory
    USING GIN ((to_tsvector('spanish', content) || to_tsvector('simple', content)));

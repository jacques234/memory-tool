ALTER TABLE agent_memory
    ADD COLUMN IF NOT EXISTS parent_id UUID REFERENCES agent_memory(id) ON DELETE CASCADE;

CREATE INDEX IF NOT EXISTS agent_memory_parent_id_idx
    ON agent_memory (parent_id);

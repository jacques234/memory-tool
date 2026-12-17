use std::path::Path;

use rusqlite::{params, params_from_iter, Connection, OptionalExtension, TransactionBehavior};
use serde_json::Value;

use crate::domain::error::MemoryError;
use crate::domain::models::Memory;

const SCHEMA_VERSION: i64 = 1;

const MIGRATION_1: &str = "
CREATE TABLE memories (
  id TEXT PRIMARY KEY,
  project_id TEXT NOT NULL,
  content TEXT NOT NULL,
  metadata TEXT NOT NULL DEFAULT '{}',
  created_at TEXT NOT NULL
);
CREATE TABLE chunks (
  id INTEGER PRIMARY KEY,
  memory_id TEXT NOT NULL REFERENCES memories(id) ON DELETE CASCADE,
  project_id TEXT NOT NULL,
  ord INTEGER NOT NULL,
  text TEXT NOT NULL,
  embedding BLOB NOT NULL
);
CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE INDEX chunks_project_idx ON chunks(project_id);
CREATE VIRTUAL TABLE chunks_fts USING fts5(
  text, content='chunks', content_rowid='id',
  tokenize='unicode61 remove_diacritics 2'
);
CREATE TRIGGER chunks_ai AFTER INSERT ON chunks BEGIN
  INSERT INTO chunks_fts(rowid, text) VALUES (new.id, new.text);
END;
CREATE TRIGGER chunks_ad AFTER DELETE ON chunks BEGIN
  INSERT INTO chunks_fts(chunks_fts, rowid, text) VALUES ('delete', old.id, old.text);
END;
";

#[derive(Debug, Clone, PartialEq)]
pub struct ChunkRow {
    pub chunk_id: i64,
    pub memory_id: String,
    pub text: String,
    pub embedding: Vec<f32>,
    pub metadata: Value,
    pub created_at: String,
}

pub struct Store {
    conn: Connection,
    dimension: usize,
}

fn db(e: rusqlite::Error) -> MemoryError {
    MemoryError::Storage(e.to_string())
}

fn encode(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|f| f.to_le_bytes()).collect()
}

fn decode(b: &[u8]) -> Vec<f32> {
    let (words, _) = b.as_chunks::<4>();
    words.iter().map(|w| f32::from_le_bytes(*w)).collect()
}

fn parse_json(s: &str) -> Value {
    serde_json::from_str(s).unwrap_or(Value::Null)
}

const CHUNK_SELECT: &str =
    "SELECT c.id, c.memory_id, c.text, c.embedding, m.metadata, m.created_at \
     FROM chunks c JOIN memories m ON m.id = c.memory_id";

fn chunk_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<ChunkRow> {
    let blob: Vec<u8> = r.get(3)?;
    let meta: String = r.get(4)?;
    Ok(ChunkRow {
        chunk_id: r.get(0)?,
        memory_id: r.get(1)?,
        text: r.get(2)?,
        embedding: decode(&blob),
        metadata: parse_json(&meta),
        created_at: r.get(5)?,
    })
}

/// Switching to WAL on a fresh file can fail with SQLITE_BUSY without honoring
/// the busy handler when another process does the same; retry briefly.
fn enable_wal(conn: &Connection) -> Result<(), MemoryError> {
    let mut attempt = 0;
    loop {
        match conn.pragma_update(None, "journal_mode", "WAL") {
            Ok(()) => return Ok(()),
            Err(_) if attempt < 100 => {
                attempt += 1;
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            Err(e) => return Err(db(e)),
        }
    }
}

fn placeholders(n: usize) -> String {
    vec!["?"; n].join(",")
}

impl Store {
    pub fn open(
        path: &Path,
        embedding_model: &str,
        dimension: usize,
    ) -> Result<Store, MemoryError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| MemoryError::Storage(e.to_string()))?;
        }
        let mut conn = Connection::open(path).map_err(db)?;
        conn.busy_timeout(std::time::Duration::from_millis(5000))
            .map_err(db)?;
        enable_wal(&conn)?;
        conn.pragma_update(None, "foreign_keys", "ON").map_err(db)?;

        // IMMEDIATE + re-check so concurrent first opens migrate only once.
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(db)?;
        let version: i64 = tx
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .map_err(db)?;
        if version == 0 {
            tx.execute_batch(MIGRATION_1).map_err(db)?;
            tx.pragma_update(None, "user_version", SCHEMA_VERSION)
                .map_err(db)?;
        }
        let stored: Option<String> = tx
            .query_row(
                "SELECT value FROM meta WHERE key='embedding_model'",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(db)?;
        let dimension = match stored {
            Some(stored) => {
                if stored != embedding_model {
                    return Err(MemoryError::ModelMismatch {
                        stored,
                        expected: embedding_model.to_string(),
                    });
                }
                let dim: String = tx
                    .query_row(
                        "SELECT value FROM meta WHERE key='embedding_dimension'",
                        [],
                        |r| r.get(0),
                    )
                    .map_err(db)?;
                dim.parse::<usize>()
                    .map_err(|e| MemoryError::Storage(e.to_string()))?
            }
            None => {
                tx.execute(
                    "INSERT INTO meta(key, value) VALUES ('embedding_model', ?1), ('embedding_dimension', ?2)",
                    params![embedding_model, dimension.to_string()],
                )
                .map_err(db)?;
                dimension
            }
        };
        tx.commit().map_err(db)?;
        Ok(Store { conn, dimension })
    }

    pub fn schema_version(&self) -> Result<i64, MemoryError> {
        self.conn
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .map_err(db)
    }

    pub fn stored_model(&self) -> Result<Option<String>, MemoryError> {
        self.conn
            .query_row(
                "SELECT value FROM meta WHERE key='embedding_model'",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(db)
    }

    pub fn insert_memory(
        &mut self,
        memory: &Memory,
        chunks: &[(String, Vec<f32>)],
    ) -> Result<(), MemoryError> {
        if let Some((_, e)) = chunks.iter().find(|(_, e)| e.len() != self.dimension) {
            return Err(MemoryError::InvalidInput(format!(
                "dimensión de embedding {} distinta de la registrada {}",
                e.len(),
                self.dimension
            )));
        }
        let metadata = serde_json::to_string(&memory.metadata)
            .map_err(|e| MemoryError::Storage(e.to_string()))?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(db)?;
        tx.execute(
            "INSERT INTO memories(id, project_id, content, metadata, created_at) VALUES (?1,?2,?3,?4,?5)",
            params![memory.id, memory.project_id, memory.content, metadata, memory.created_at],
        )
        .map_err(db)?;
        {
            let mut stmt = tx
                .prepare(
                    "INSERT INTO chunks(memory_id, project_id, ord, text, embedding) VALUES (?1,?2,?3,?4,?5)",
                )
                .map_err(db)?;
            for (ord, (text, emb)) in chunks.iter().enumerate() {
                stmt.execute(params![
                    memory.id,
                    memory.project_id,
                    ord as i64,
                    text,
                    encode(emb)
                ])
                .map_err(db)?;
            }
        }
        tx.commit().map_err(db)
    }

    pub fn delete_memory(&mut self, id: &str) -> Result<bool, MemoryError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(db)?;
        tx.execute("DELETE FROM chunks WHERE memory_id = ?1", params![id])
            .map_err(db)?;
        let n = tx
            .execute("DELETE FROM memories WHERE id = ?1", params![id])
            .map_err(db)?;
        tx.commit().map_err(db)?;
        Ok(n > 0)
    }

    pub fn project_chunks(&self, project_id: &str) -> Result<Vec<ChunkRow>, MemoryError> {
        let sql = format!("{CHUNK_SELECT} WHERE c.project_id = ?1 ORDER BY c.id");
        let mut stmt = self.conn.prepare(&sql).map_err(db)?;
        let rows = stmt.query_map(params![project_id], chunk_row).map_err(db)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(db)
    }

    pub fn lexical_search(
        &self,
        project_id: &str,
        match_expr: &str,
        limit: usize,
    ) -> Result<Vec<i64>, MemoryError> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT c.id FROM chunks_fts JOIN chunks c ON c.id = chunks_fts.rowid \
                 WHERE chunks_fts MATCH ?1 AND c.project_id = ?2 \
                 ORDER BY bm25(chunks_fts) ASC LIMIT ?3",
            )
            .map_err(db)?;
        let rows = stmt
            .query_map(params![match_expr, project_id, limit as i64], |r| r.get(0))
            .map_err(db)?;
        rows.collect::<Result<Vec<i64>, _>>().map_err(db)
    }

    pub fn chunks_by_ids(&self, ids: &[i64]) -> Result<Vec<ChunkRow>, MemoryError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let sql = format!("{CHUNK_SELECT} WHERE c.id IN ({})", placeholders(ids.len()));
        let mut stmt = self.conn.prepare(&sql).map_err(db)?;
        let rows = stmt
            .query_map(params_from_iter(ids.iter()), chunk_row)
            .map_err(db)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(db)
    }

    pub fn memories_by_ids(&self, ids: &[String]) -> Result<Vec<Memory>, MemoryError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let sql = format!(
            "SELECT id, project_id, content, metadata, created_at FROM memories WHERE id IN ({})",
            placeholders(ids.len())
        );
        let mut stmt = self.conn.prepare(&sql).map_err(db)?;
        let rows = stmt
            .query_map(params_from_iter(ids.iter()), |r| {
                let meta: String = r.get(3)?;
                Ok(Memory {
                    id: r.get(0)?,
                    project_id: r.get(1)?,
                    content: r.get(2)?,
                    metadata: parse_json(&meta),
                    created_at: r.get(4)?,
                })
            })
            .map_err(db)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(db)
    }
}

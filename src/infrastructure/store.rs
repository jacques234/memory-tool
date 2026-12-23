use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{
    params, params_from_iter, Connection, OptionalExtension, Transaction, TransactionBehavior,
};
use serde_json::Value;

use crate::domain::error::MemoryError;
use crate::domain::models::{Kind, Memory};

const SCHEMA_VERSION: i64 = 2;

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

const MIGRATION_2: &str = "
ALTER TABLE memories ADD COLUMN kind TEXT NOT NULL DEFAULT 'project'
  CHECK (kind IN ('project','decision','gotcha','command','preference'));
ALTER TABLE memories ADD COLUMN updated_at TEXT;
UPDATE memories SET updated_at = created_at;
UPDATE memories SET kind = json_extract(metadata, '$.type')
  WHERE CASE WHEN json_valid(metadata) THEN json_extract(metadata, '$.type') END IN ('project','decision','gotcha','command','preference');
CREATE INDEX memories_project_kind_idx ON memories(project_id, kind, updated_at);
";

#[derive(Debug, Clone, PartialEq)]
pub struct ChunkRow {
    pub chunk_id: i64,
    pub memory_id: String,
    pub text: String,
    pub embedding: Vec<f32>,
    pub metadata: Value,
    pub kind: Kind,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Default)]
pub struct ListFilter {
    pub project_id: Option<String>,
    pub kind: Option<Kind>,
    pub limit: Option<usize>,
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
    "SELECT c.id, c.memory_id, c.text, c.embedding, m.metadata, m.created_at, m.kind, COALESCE(m.updated_at, m.created_at) \
     FROM chunks c JOIN memories m ON m.id = c.memory_id";

fn kind_col(r: &rusqlite::Row<'_>, idx: usize) -> rusqlite::Result<Kind> {
    let s: String = r.get(idx)?;
    Kind::parse(&s).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(idx, rusqlite::types::Type::Text, Box::new(e))
    })
}

const MEMORY_SELECT: &str =
    "SELECT id, project_id, kind, content, metadata, created_at, COALESCE(updated_at, created_at) FROM memories";

fn memory_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Memory> {
    let meta: String = r.get(4)?;
    Ok(Memory {
        id: r.get(0)?,
        project_id: r.get(1)?,
        kind: kind_col(r, 2)?,
        content: r.get(3)?,
        metadata: parse_json(&meta),
        created_at: r.get(5)?,
        updated_at: r.get(6)?,
    })
}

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
        kind: kind_col(r, 6)?,
        updated_at: r.get(7)?,
    })
}

/// Switching to WAL on a fresh file can fail with SQLITE_BUSY without honoring
/// the busy handler when another process does the same; retry briefly (only on busy/locked, up to the busy timeout).
fn enable_wal(conn: &Connection, max_wait: Duration) -> Result<(), MemoryError> {
    let started = std::time::Instant::now();
    loop {
        match conn.pragma_update(None, "journal_mode", "WAL") {
            Ok(()) => return Ok(()),
            Err(rusqlite::Error::SqliteFailure(f, _))
                if matches!(
                    f.code,
                    rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked
                ) && started.elapsed() < max_wait =>
            {
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => return Err(db(e)),
        }
    }
}

fn placeholders(n: usize) -> String {
    vec!["?"; n].join(",")
}

/// Opens the connection with WAL, foreign keys and the given busy timeout.
fn connect(path: &Path, busy_timeout: Duration) -> Result<Connection, MemoryError> {
    let conn = Connection::open(path).map_err(db)?;
    conn.busy_timeout(busy_timeout).map_err(db)?;
    enable_wal(&conn, busy_timeout)?;
    conn.pragma_update(None, "foreign_keys", "ON").map_err(db)?;
    Ok(conn)
}

fn user_version(conn: &Connection) -> Result<i64, MemoryError> {
    conn.pragma_query_value(None, "user_version", |r| r.get(0))
        .map_err(db)
}

/// Where the copy of a database at schema `version` goes: `memory.db.v<N>.bak`.
fn backup_path(path: &Path, version: i64) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(format!(".v{version}.bak"));
    PathBuf::from(name)
}

/// Copies the database to `memory.db.v<N>.bak` before a migration changes it.
/// Runs on its own connection while the caller holds the write lock, so the
/// copy is exactly the pre-migration state (WAL readers are not blocked).
/// `VACUUM INTO` writes a temporary file that is then renamed, so the backup
/// is either complete or absent.
fn backup_before_migration(
    path: &Path,
    version: i64,
    busy_timeout: Duration,
) -> Result<(), MemoryError> {
    let target = backup_path(path, version);
    let fail = |e: String| {
        MemoryError::Storage(format!(
            "no se pudo guardar la copia {} antes de actualizar la base de datos: {e}",
            target.display()
        ))
    };
    let mut temp = target.as_os_str().to_owned();
    temp.push(".tmp");
    let temp = PathBuf::from(temp);
    match std::fs::remove_file(&temp) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(fail(e.to_string())),
    }
    let result = (|| -> Result<(), String> {
        let reader = Connection::open(path).map_err(|e| e.to_string())?;
        reader
            .busy_timeout(busy_timeout)
            .map_err(|e| e.to_string())?;
        reader
            .execute("VACUUM INTO ?1", params![temp.to_string_lossy()])
            .map_err(|e| e.to_string())?;
        drop(reader);
        std::fs::rename(&temp, &target).map_err(|e| e.to_string())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result.map_err(fail)
}

/// Applies pending migrations (v0 -> 1 -> 2) inside the caller's IMMEDIATE
/// transaction. A database that already has data is copied first; one written
/// by a newer memory-tool is refused, because this binary would misread it.
fn migrate(tx: &Transaction<'_>, path: &Path, busy_timeout: Duration) -> Result<(), MemoryError> {
    let version = user_version(tx)?;
    if version > SCHEMA_VERSION {
        return Err(MemoryError::Storage(format!(
            "{} tiene el esquema v{version} y este binario solo entiende hasta v{SCHEMA_VERSION}: \
             actualiza memory-tool",
            path.display()
        )));
    }
    if (1..SCHEMA_VERSION).contains(&version) {
        backup_before_migration(path, version, busy_timeout)?;
    }
    if version < 1 {
        tx.execute_batch(MIGRATION_1).map_err(db)?;
    }
    if version < 2 {
        tx.execute_batch(MIGRATION_2).map_err(db)?;
    }
    if version < SCHEMA_VERSION {
        tx.pragma_update(None, "user_version", SCHEMA_VERSION)
            .map_err(db)?;
    }
    Ok(())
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
        let busy_timeout = Duration::from_millis(5000);
        let mut conn = connect(path, busy_timeout)?;
        // IMMEDIATE + re-check so concurrent first opens migrate only once.
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(db)?;
        migrate(&tx, path, busy_timeout)?;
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

    /// Opens an existing database without creating it and without checking the
    /// embedding model. Returns `None` when the file does not exist.
    pub fn open_existing(
        path: &Path,
        busy_timeout: Duration,
    ) -> Result<Option<Store>, MemoryError> {
        if !path.exists() {
            return Ok(None);
        }
        let mut conn = connect(path, busy_timeout)?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(db)?;
        migrate(&tx, path, busy_timeout)?;
        let stored: Option<String> = tx
            .query_row(
                "SELECT value FROM meta WHERE key='embedding_dimension'",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(db)?;
        let dimension = match stored {
            Some(d) => d
                .parse::<usize>()
                .map_err(|e| MemoryError::Storage(e.to_string()))?,
            None => 0,
        };
        tx.commit().map_err(db)?;
        Ok(Some(Store { conn, dimension }))
    }

    pub fn schema_version(&self) -> Result<i64, MemoryError> {
        user_version(&self.conn)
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
            "INSERT INTO memories(id, project_id, kind, content, metadata, created_at, updated_at) VALUES (?1,?2,?3,?4,?5,?6,?7)",
            params![
                memory.id,
                memory.project_id,
                memory.kind.as_str(),
                memory.content,
                metadata,
                memory.created_at,
                memory.updated_at
            ],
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
        let sql = format!("{MEMORY_SELECT} WHERE id IN ({})", placeholders(ids.len()));
        let mut stmt = self.conn.prepare(&sql).map_err(db)?;
        let rows = stmt
            .query_map(params_from_iter(ids.iter()), memory_row)
            .map_err(db)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(db)
    }

    pub fn get_memory(&self, id: &str) -> Result<Option<Memory>, MemoryError> {
        let sql = format!("{MEMORY_SELECT} WHERE id = ?1");
        self.conn
            .query_row(&sql, params![id], memory_row)
            .optional()
            .map_err(db)
    }

    /// Rewrites kind, content, metadata and updated_at. When `chunks` is `Some`
    /// the memory's chunks are replaced (FTS follows through the triggers).
    pub fn update_memory(
        &mut self,
        memory: &Memory,
        chunks: Option<&[(String, Vec<f32>)]>,
    ) -> Result<(), MemoryError> {
        if let Some((_, e)) = chunks
            .into_iter()
            .flatten()
            .find(|(_, e)| e.len() != self.dimension)
        {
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
        let n = tx
            .execute(
                "UPDATE memories SET kind = ?2, content = ?3, metadata = ?4, updated_at = ?5 WHERE id = ?1",
                params![
                    memory.id,
                    memory.kind.as_str(),
                    memory.content,
                    metadata,
                    memory.updated_at
                ],
            )
            .map_err(db)?;
        if n == 0 {
            return Err(MemoryError::InvalidInput(format!(
                "no existe la memoria {}",
                memory.id
            )));
        }
        if let Some(chunks) = chunks {
            tx.execute(
                "DELETE FROM chunks WHERE memory_id = ?1",
                params![memory.id],
            )
            .map_err(db)?;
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

    pub fn list_memories(&self, filter: &ListFilter) -> Result<Vec<Memory>, MemoryError> {
        let mut sql = format!("{MEMORY_SELECT} WHERE 1=1");
        let mut args: Vec<rusqlite::types::Value> = Vec::new();
        if let Some(p) = &filter.project_id {
            sql.push_str(" AND project_id = ?");
            args.push(p.clone().into());
        }
        if let Some(k) = filter.kind {
            sql.push_str(" AND kind = ?");
            args.push(k.as_str().to_string().into());
        }
        sql.push_str(" ORDER BY COALESCE(updated_at, created_at) DESC, id");
        if let Some(limit) = filter.limit {
            sql.push_str(" LIMIT ?");
            args.push((limit as i64).into());
        }
        let mut stmt = self.conn.prepare(&sql).map_err(db)?;
        let rows = stmt
            .query_map(params_from_iter(args.iter()), memory_row)
            .map_err(db)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(db)
    }

    pub fn content_exists(&self, project_id: &str, content: &str) -> Result<bool, MemoryError> {
        self.conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM memories WHERE project_id = ?1 AND content = ?2)",
                params![project_id, content],
                |r| r.get(0),
            )
            .map_err(db)
    }
}

use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{
    params, params_from_iter, Connection, OptionalExtension, ToSql, Transaction,
    TransactionBehavior,
};
use serde_json::Value;

use crate::domain::error::MemoryError;
use crate::domain::models::{Kind, Memory, Status};

const SCHEMA_VERSION: i64 = 3;

/// Days a memory stays in the trash before `Store::open` purges it.
pub const TRASH_RETENTION_DAYS: i64 = 30;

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

const MIGRATION_3: &str = "
ALTER TABLE memories ADD COLUMN status TEXT NOT NULL DEFAULT 'active'
  CHECK (status IN ('active','superseded','deleted'));
ALTER TABLE memories ADD COLUMN superseded_by TEXT;
ALTER TABLE memories ADD COLUMN rejected INTEGER NOT NULL DEFAULT 0 CHECK (rejected IN (0,1));
ALTER TABLE memories ADD COLUMN deleted_at TEXT;
";

/// Phrases that, up to schema v2, made search hide a chunk as a discarded
/// decision. Migration 3 turns them into the `rejected` flag once; from then
/// on the flag is set by whoever stores the memory, in any language.
const LEGACY_REJECTION_MARKERS: &[&str] = &[
    "descartamos",
    "descartado",
    "descartada",
    "se descartó",
    "rechazamos",
    "se rechazó",
    "no usaremos",
    "no se usará",
    "no se usarán",
];

/// Marks as rejected the memories that search used to hide entirely: those
/// whose every chunk carries a legacy marker.
fn mark_legacy_rejections(tx: &Transaction<'_>) -> Result<(), MemoryError> {
    let mut all_marked: std::collections::BTreeMap<String, bool> =
        std::collections::BTreeMap::new();
    {
        let mut stmt = tx
            .prepare("SELECT memory_id, text FROM chunks")
            .map_err(db)?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(db)?;
        for row in rows {
            let (memory_id, text) = row.map_err(db)?;
            let lower = text.to_lowercase();
            let marked = LEGACY_REJECTION_MARKERS.iter().any(|m| lower.contains(m));
            let entry = all_marked.entry(memory_id).or_insert(true);
            *entry = *entry && marked;
        }
    }
    for (memory_id, _) in all_marked.iter().filter(|(_, marked)| **marked) {
        tx.execute(
            "UPDATE memories SET rejected = 1 WHERE id = ?1",
            params![memory_id],
        )
        .map_err(db)?;
    }
    Ok(())
}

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
    pub rejected: bool,
}

#[derive(Debug, Clone, Default)]
pub struct ListFilter {
    pub project_id: Option<String>,
    pub kind: Option<Kind>,
    pub limit: Option<usize>,
    /// Statuses to list; empty means only active memories.
    pub statuses: Vec<Status>,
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
    "SELECT c.id, c.memory_id, c.text, c.embedding, m.metadata, m.created_at, m.kind, COALESCE(m.updated_at, m.created_at), m.rejected \
     FROM chunks c JOIN memories m ON m.id = c.memory_id";

/// SQL condition on `memories m` for what search may see: active memories,
/// plus superseded ones when the history is asked for. Never the trash.
fn visible(with_history: bool) -> &'static str {
    if with_history {
        "m.status IN ('active','superseded')"
    } else {
        "m.status = 'active'"
    }
}

fn kind_col(r: &rusqlite::Row<'_>, idx: usize) -> rusqlite::Result<Kind> {
    let s: String = r.get(idx)?;
    Kind::parse(&s).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(idx, rusqlite::types::Type::Text, Box::new(e))
    })
}

fn status_col(r: &rusqlite::Row<'_>, idx: usize) -> rusqlite::Result<Status> {
    let s: String = r.get(idx)?;
    Status::parse(&s).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(idx, rusqlite::types::Type::Text, Box::new(e))
    })
}

const MEMORY_SELECT: &str =
    "SELECT id, project_id, kind, content, metadata, created_at, COALESCE(updated_at, created_at), \
     status, superseded_by, rejected, deleted_at FROM memories";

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
        status: status_col(r, 7)?,
        superseded_by: r.get(8)?,
        rejected: r.get(9)?,
        deleted_at: r.get(10)?,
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
        rejected: r.get(8)?,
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

/// Applies pending migrations (v0 -> 1 -> 2 -> 3) inside the caller's IMMEDIATE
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
    if version < 3 {
        tx.execute_batch(MIGRATION_3).map_err(db)?;
        mark_legacy_rejections(tx)?;
    }
    if version < SCHEMA_VERSION {
        tx.pragma_update(None, "user_version", SCHEMA_VERSION)
            .map_err(db)?;
    }
    Ok(())
}

/// Shortest id prefix `Store::resolve_id` accepts; the ids shown to agents
/// and in `list` are 8 characters long.
const MIN_ID_PREFIX: usize = 8;

fn insert_chunks(
    tx: &Transaction<'_>,
    memory: &Memory,
    chunks: &[(String, Vec<f32>)],
) -> Result<(), MemoryError> {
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
    Ok(())
}

fn insert_rows(
    tx: &Transaction<'_>,
    memory: &Memory,
    chunks: &[(String, Vec<f32>)],
) -> Result<(), MemoryError> {
    let metadata =
        serde_json::to_string(&memory.metadata).map_err(|e| MemoryError::Storage(e.to_string()))?;
    tx.execute(
        "INSERT INTO memories(id, project_id, kind, content, metadata, created_at, updated_at, \
         status, superseded_by, rejected, deleted_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
        params![
            memory.id,
            memory.project_id,
            memory.kind.as_str(),
            memory.content,
            metadata,
            memory.created_at,
            memory.updated_at,
            memory.status.as_str(),
            memory.superseded_by,
            memory.rejected,
            memory.deleted_at
        ],
    )
    .map_err(db)?;
    insert_chunks(tx, memory, chunks)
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
        let mut store = Store { conn, dimension };
        let cutoff = chrono::Utc::now() - chrono::Duration::days(TRASH_RETENTION_DAYS);
        if let Err(e) = store.purge_deleted(&cutoff.to_rfc3339()) {
            eprintln!("no se pudo vaciar la papelera antigua: {e}");
        }
        Ok(store)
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

    fn check_dimension(&self, chunks: &[(String, Vec<f32>)]) -> Result<(), MemoryError> {
        match chunks.iter().find(|(_, e)| e.len() != self.dimension) {
            Some((_, e)) => Err(MemoryError::InvalidInput(format!(
                "dimensión de embedding {} distinta de la registrada {}",
                e.len(),
                self.dimension
            ))),
            None => Ok(()),
        }
    }

    pub fn insert_memory(
        &mut self,
        memory: &Memory,
        chunks: &[(String, Vec<f32>)],
    ) -> Result<(), MemoryError> {
        self.check_dimension(chunks)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(db)?;
        insert_rows(&tx, memory, chunks)?;
        tx.commit().map_err(db)
    }

    /// Inserts `memory` and, in the same transaction, marks the active memory
    /// `old_id` as superseded by it. Nothing is written if `old_id` is not an
    /// active memory.
    pub fn insert_superseding(
        &mut self,
        memory: &Memory,
        chunks: &[(String, Vec<f32>)],
        old_id: &str,
    ) -> Result<(), MemoryError> {
        self.check_dimension(chunks)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(db)?;
        insert_rows(&tx, memory, chunks)?;
        let n = tx
            .execute(
                "UPDATE memories SET status = 'superseded', superseded_by = ?2 \
                 WHERE id = ?1 AND status = 'active'",
                params![old_id, memory.id],
            )
            .map_err(db)?;
        if n == 0 {
            return Err(MemoryError::InvalidInput(format!(
                "no hay una memoria vigente con id {old_id}"
            )));
        }
        tx.commit().map_err(db)
    }

    /// Erases a memory for good, whatever its status.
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

    /// Chunks of the active memories of the given projects.
    pub fn project_chunks(&self, projects: &[&str]) -> Result<Vec<ChunkRow>, MemoryError> {
        self.chunks_of(projects, false)
    }

    /// Chunks of the active and superseded memories of the given projects.
    pub fn project_chunks_with_history(
        &self,
        projects: &[&str],
    ) -> Result<Vec<ChunkRow>, MemoryError> {
        self.chunks_of(projects, true)
    }

    fn chunks_of(
        &self,
        projects: &[&str],
        with_history: bool,
    ) -> Result<Vec<ChunkRow>, MemoryError> {
        if projects.is_empty() {
            return Ok(Vec::new());
        }
        let sql = format!(
            "{CHUNK_SELECT} WHERE c.project_id IN ({}) AND {} ORDER BY c.id",
            placeholders(projects.len()),
            visible(with_history)
        );
        let mut stmt = self.conn.prepare(&sql).map_err(db)?;
        let rows = stmt
            .query_map(params_from_iter(projects.iter()), chunk_row)
            .map_err(db)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(db)
    }

    /// Full-text matches among the active memories of the given projects,
    /// best first.
    pub fn lexical_search(
        &self,
        projects: &[&str],
        match_expr: &str,
        limit: usize,
    ) -> Result<Vec<i64>, MemoryError> {
        self.lexical(projects, match_expr, limit, false)
    }

    /// Like `lexical_search`, also over superseded memories.
    pub fn lexical_search_with_history(
        &self,
        projects: &[&str],
        match_expr: &str,
        limit: usize,
    ) -> Result<Vec<i64>, MemoryError> {
        self.lexical(projects, match_expr, limit, true)
    }

    fn lexical(
        &self,
        projects: &[&str],
        match_expr: &str,
        limit: usize,
        with_history: bool,
    ) -> Result<Vec<i64>, MemoryError> {
        if projects.is_empty() {
            return Ok(Vec::new());
        }
        let sql = format!(
            "SELECT c.id FROM chunks_fts JOIN chunks c ON c.id = chunks_fts.rowid \
             JOIN memories m ON m.id = c.memory_id \
             WHERE chunks_fts MATCH ? AND c.project_id IN ({}) AND {} \
             ORDER BY bm25(chunks_fts) ASC LIMIT ?",
            placeholders(projects.len()),
            visible(with_history)
        );
        let limit = limit as i64;
        let mut values: Vec<&dyn ToSql> = vec![&match_expr];
        values.extend(projects.iter().map(|p| p as &dyn ToSql));
        values.push(&limit);
        let mut stmt = self.conn.prepare(&sql).map_err(db)?;
        let rows = stmt
            .query_map(values.as_slice(), |r| r.get(0))
            .map_err(db)?;
        rows.collect::<Result<Vec<i64>, _>>().map_err(db)
    }

    /// Erases the trashed memories whose `deleted_at` is before `before`
    /// (RFC 3339, UTC) and returns how many there were.
    pub fn purge_deleted(&mut self, before: &str) -> Result<usize, MemoryError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(db)?;
        tx.execute(
            "DELETE FROM chunks WHERE memory_id IN \
             (SELECT id FROM memories WHERE status = 'deleted' AND deleted_at < ?1)",
            params![before],
        )
        .map_err(db)?;
        let n = tx
            .execute(
                "DELETE FROM memories WHERE status = 'deleted' AND deleted_at < ?1",
                params![before],
            )
            .map_err(db)?;
        tx.commit().map_err(db)?;
        Ok(n)
    }

    /// The full id for `text`: itself when a memory has that id, otherwise the
    /// only memory whose id starts with it (8 characters or more). `None`
    /// when nothing matches; an error when several do.
    pub fn resolve_id(&self, text: &str) -> Result<Option<String>, MemoryError> {
        let exact: Option<String> = self
            .conn
            .query_row(
                "SELECT id FROM memories WHERE id = ?1",
                params![text],
                |r| r.get(0),
            )
            .optional()
            .map_err(db)?;
        if exact.is_some() || text.chars().count() < MIN_ID_PREFIX {
            return Ok(exact);
        }
        let mut stmt = self
            .conn
            .prepare("SELECT id FROM memories WHERE substr(id, 1, length(?1)) = ?1 LIMIT 2")
            .map_err(db)?;
        let mut ids = stmt
            .query_map(params![text], |r| r.get::<_, String>(0))
            .map_err(db)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db)?;
        if ids.len() > 1 {
            return Err(MemoryError::InvalidInput(format!(
                "el id {text} coincide con varias memorias: usa el id completo"
            )));
        }
        Ok(ids.pop())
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

    /// Rewrites every field but the id, the project and created_at. When `chunks` is `Some`
    /// the memory's chunks are replaced (FTS follows through the triggers).
    pub fn update_memory(
        &mut self,
        memory: &Memory,
        chunks: Option<&[(String, Vec<f32>)]>,
    ) -> Result<(), MemoryError> {
        self.check_dimension(chunks.unwrap_or_default())?;
        let metadata = serde_json::to_string(&memory.metadata)
            .map_err(|e| MemoryError::Storage(e.to_string()))?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(db)?;
        let n = tx
            .execute(
                "UPDATE memories SET kind = ?2, content = ?3, metadata = ?4, updated_at = ?5, \
                 status = ?6, superseded_by = ?7, rejected = ?8, deleted_at = ?9, \
                 project_id = ?10 WHERE id = ?1",
                params![
                    memory.id,
                    memory.kind.as_str(),
                    memory.content,
                    metadata,
                    memory.updated_at,
                    memory.status.as_str(),
                    memory.superseded_by,
                    memory.rejected,
                    memory.deleted_at,
                    memory.project_id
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
            insert_chunks(&tx, memory, chunks)?;
        } else {
            tx.execute(
                "UPDATE chunks SET project_id = ?2 WHERE memory_id = ?1",
                params![memory.id, memory.project_id],
            )
            .map_err(db)?;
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
        let statuses: &[Status] = if filter.statuses.is_empty() {
            &[Status::Active]
        } else {
            &filter.statuses
        };
        sql.push_str(&format!(
            " AND status IN ({})",
            placeholders(statuses.len())
        ));
        args.extend(statuses.iter().map(|s| s.as_str().to_string().into()));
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

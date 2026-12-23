mod common;

use common::{memory, temp_store, TestError};
use memory_tool::domain::error::MemoryError;
use memory_tool::domain::models::Kind;
use memory_tool::infrastructure::store::{ListFilter, Store};
use serde_json::json;
use std::time::Duration;

fn emb(dim: usize) -> Vec<f32> {
    vec![0.5; dim]
}

#[test]
fn open_creates_schema_and_records_model() -> Result<(), TestError> {
    let (dir, store) = temp_store("test-hash", 4)?;
    assert_eq!(store.schema_version()?, 2);
    assert_eq!(store.stored_model()?, Some("test-hash".to_string()));
    assert!(dir.path().join("nested").join("memory.db").exists());
    Ok(())
}

#[test]
fn reopen_with_other_model_fails() -> Result<(), TestError> {
    let (dir, store) = temp_store("test-hash", 4)?;
    drop(store);
    let err = Store::open(&dir.path().join("nested").join("memory.db"), "otro", 4).err();
    assert_eq!(
        err,
        Some(MemoryError::ModelMismatch {
            stored: "test-hash".into(),
            expected: "otro".into()
        })
    );
    Ok(())
}

#[test]
fn fp32_e5_database_is_rejected() -> Result<(), TestError> {
    use memory_tool::infrastructure::models::{EMBEDDING_DIMENSION, EMBEDDING_MODEL_ID};
    let (dir, store) = temp_store("intfloat/multilingual-e5-small", EMBEDDING_DIMENSION)?;
    drop(store);
    let path = dir.path().join("nested").join("memory.db");
    let err = Store::open(&path, EMBEDDING_MODEL_ID, EMBEDDING_DIMENSION).err();
    assert_eq!(
        err,
        Some(MemoryError::ModelMismatch {
            stored: "intfloat/multilingual-e5-small".into(),
            expected: EMBEDDING_MODEL_ID.into()
        })
    );
    Ok(())
}

#[test]
fn insert_is_atomic() -> Result<(), TestError> {
    let (_d, mut store) = temp_store("test-hash", 4)?;
    let m = memory("A", "hola", json!({}));
    let chunks = vec![("ok".to_string(), emb(4)), ("bad".to_string(), emb(3))];
    let res = store.insert_memory(&m, &chunks);
    assert!(matches!(res, Err(MemoryError::InvalidInput(_))));
    assert!(store.project_chunks("A")?.is_empty());
    assert!(store.memories_by_ids(&[m.id])?.is_empty());
    Ok(())
}

#[test]
fn project_chunks_isolated_by_project() -> Result<(), TestError> {
    let (_d, mut store) = temp_store("test-hash", 4)?;
    let a = memory("A", "uno", json!({"env":"prod"}));
    let b = memory("B", "dos", json!({}));
    store.insert_memory(&a, &[("uno".into(), emb(4))])?;
    store.insert_memory(&b, &[("dos".into(), emb(4))])?;
    let rows = store.project_chunks("A")?;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].memory_id, a.id);
    assert_eq!(rows[0].metadata, json!({"env":"prod"}));
    assert_eq!(rows[0].created_at, a.created_at);
    assert_eq!(rows[0].embedding, emb(4));
    let by_id = store.chunks_by_ids(&[rows[0].chunk_id])?;
    assert_eq!(by_id.len(), 1);
    assert_eq!(store.memories_by_ids(std::slice::from_ref(&a.id))?, vec![a]);
    Ok(())
}

#[test]
fn lexical_search_finds_code() -> Result<(), TestError> {
    let (_d, mut store) = temp_store("test-hash", 4)?;
    let m = memory("A", "código ERR_PG_LOCK_9042 en facturas", json!({}));
    store.insert_memory(&m, &[(m.content.clone(), emb(4))])?;
    let id = store.project_chunks("A")?[0].chunk_id;
    assert_eq!(
        store.lexical_search("A", "\"ERR_PG_LOCK_9042\"", 5)?,
        vec![id]
    );
    assert!(store
        .lexical_search("B", "\"ERR_PG_LOCK_9042\"", 5)?
        .is_empty());
    Ok(())
}

#[test]
fn lexical_ignores_accents() -> Result<(), TestError> {
    let (_d, mut store) = temp_store("test-hash", 4)?;
    let m = memory("A", "migración", json!({}));
    store.insert_memory(&m, &[("migración".into(), emb(4))])?;
    assert_eq!(store.lexical_search("A", "\"migracion\"", 5)?.len(), 1);
    Ok(())
}

#[test]
fn delete_removes_memory_chunks_and_fts() -> Result<(), TestError> {
    let (_d, mut store) = temp_store("test-hash", 4)?;
    let m = memory("A", "borrame pronto", json!({}));
    store.insert_memory(&m, &[("borrame pronto".into(), emb(4))])?;
    assert!(store.delete_memory(&m.id)?);
    assert!(store.project_chunks("A")?.is_empty());
    assert!(store.lexical_search("A", "\"borrame\"", 5)?.is_empty());
    assert!(!store.delete_memory(&m.id)?);
    Ok(())
}

#[test]
fn concurrent_writers_do_not_fail() -> Result<(), TestError> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("memory.db");
    let handles: Vec<_> = (0..2)
        .map(|t| {
            let path = path.clone();
            std::thread::spawn(move || -> Result<(), String> {
                let mut store = Store::open(&path, "test-hash", 4).map_err(|e| e.to_string())?;
                for i in 0..50 {
                    let m = memory("A", &format!("t{t} i{i}"), json!({}));
                    store
                        .insert_memory(&m, &[(m.content.clone(), emb(4))])
                        .map_err(|e| e.to_string())?;
                }
                Ok(())
            })
        })
        .collect();
    for h in handles {
        h.join().map_err(|_| "thread panicked")??;
    }
    let store = Store::open(&path, "test-hash", 4)?;
    assert_eq!(store.project_chunks("A")?.len(), 100);
    Ok(())
}

const V1_SQL: &str = "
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

const V1_METADATA: [&str; 3] = [r#"{"type":"decision"}"#, r#"{"type":"otro"}"#, "{}"];

fn create_v1_db(path: &std::path::Path) -> Result<(), TestError> {
    let conn = rusqlite::Connection::open(path)?;
    conn.execute_batch(V1_SQL)?;
    for (i, meta) in V1_METADATA.iter().enumerate() {
        conn.execute(
            "INSERT INTO memories(id, project_id, content, metadata, created_at) VALUES (?1,'A',?2,?3,?4)",
            rusqlite::params![format!("m{i}"), format!("contenido{i}"), meta, format!("2026-01-0{}T00:00:00+00:00", i + 1)],
        )?;
        let emb: Vec<u8> = [0.5_f32; 4].iter().flat_map(|f| f.to_le_bytes()).collect();
        conn.execute(
            "INSERT INTO chunks(memory_id, project_id, ord, text, embedding) VALUES (?1,'A',0,?2,?3)",
            rusqlite::params![format!("m{i}"), format!("contenido{i}"), emb],
        )?;
    }
    conn.execute(
        "INSERT INTO meta(key, value) VALUES ('embedding_model','test-hash'),('embedding_dimension','4')",
        [],
    )?;
    conn.pragma_update(None, "user_version", 1)?;
    Ok(())
}

#[test]
fn migrates_v1_database_keeping_memories() -> Result<(), TestError> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("memory.db");
    create_v1_db(&path)?;
    let store = Store::open(&path, "test-hash", 4)?;
    assert_eq!(store.schema_version()?, 2);
    let expected = [Kind::Decision, Kind::Project, Kind::Project];
    for (i, kind) in expected.iter().enumerate() {
        let m = store.get_memory(&format!("m{i}"))?.ok_or("missing")?;
        assert_eq!(m.kind, *kind);
        assert_eq!(m.updated_at, m.created_at);
        assert_eq!(
            m.metadata,
            serde_json::from_str::<serde_json::Value>(V1_METADATA[i])?
        );
    }
    assert_eq!(store.lexical_search("A", "contenido1", 5)?.len(), 1);
    Ok(())
}

#[test]
fn concurrent_v1_migration_runs_once() -> Result<(), TestError> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("memory.db");
    create_v1_db(&path)?;
    let handles: Vec<_> = (0..2)
        .map(|_| {
            let path = path.clone();
            std::thread::spawn(move || -> Result<i64, String> {
                let store = Store::open(&path, "test-hash", 4).map_err(|e| e.to_string())?;
                store.schema_version().map_err(|e| e.to_string())
            })
        })
        .collect();
    for h in handles {
        assert_eq!(h.join().map_err(|_| "thread panicked")??, 2);
    }
    Ok(())
}

#[test]
fn invalid_kind_is_rejected_by_schema() -> Result<(), TestError> {
    let (dir, store) = temp_store("test-hash", 4)?;
    let m = memory("A", "hola", json!({}));
    let mut store = store;
    store.insert_memory(&m, &[(m.content.clone(), emb(4))])?;
    drop(store);
    let conn = rusqlite::Connection::open(dir.path().join("nested").join("memory.db"))?;
    let res = conn.execute("UPDATE memories SET kind='nota'", []);
    assert!(res.is_err());
    Ok(())
}

#[test]
fn open_existing_does_not_create() -> Result<(), TestError> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("nope").join("memory.db");
    assert!(Store::open_existing(&path, Duration::from_millis(500))?.is_none());
    assert!(!path.exists());
    assert!(!path.parent().ok_or("parent")?.exists());
    Ok(())
}

#[test]
fn open_existing_ignores_model() -> Result<(), TestError> {
    let (dir, store) = temp_store("a", 4)?;
    drop(store);
    let path = dir.path().join("nested").join("memory.db");
    let store = Store::open_existing(&path, Duration::from_millis(500))?.ok_or("none")?;
    assert_eq!(store.schema_version()?, 2);
    assert_eq!(store.stored_model()?, Some("a".to_string()));
    Ok(())
}

#[test]
fn update_replaces_chunks_and_fts() -> Result<(), TestError> {
    let (_d, mut store) = temp_store("test-hash", 4)?;
    let m = memory("A", "alfa viejo", json!({}));
    store.insert_memory(&m, &[(m.content.clone(), emb(4))])?;
    let mut updated = store.get_memory(&m.id)?.ok_or("missing")?;
    updated.content = "omega nuevo".into();
    updated.kind = Kind::Gotcha;
    updated.updated_at = "2030-01-01T00:00:00+00:00".into();
    store.update_memory(&updated, Some(&[(updated.content.clone(), emb(4))]))?;
    assert!(store.lexical_search("A", "alfa", 5)?.is_empty());
    assert_eq!(store.lexical_search("A", "omega", 5)?.len(), 1);
    let got = store.get_memory(&m.id)?.ok_or("missing")?;
    assert_eq!(got.content, "omega nuevo");
    assert_eq!(got.kind, Kind::Gotcha);
    assert_eq!(got.updated_at, "2030-01-01T00:00:00+00:00");
    assert_eq!(got.created_at, m.created_at);
    // Without chunks the old ones stay.
    updated.kind = Kind::Command;
    store.update_memory(&updated, None)?;
    assert_eq!(store.lexical_search("A", "omega", 5)?.len(), 1);
    Ok(())
}

#[test]
fn list_filters_and_orders() -> Result<(), TestError> {
    let (_d, mut store) = temp_store("test-hash", 4)?;
    let mut ids = Vec::new();
    for (i, (project, kind)) in [
        ("A", Kind::Project),
        ("A", Kind::Decision),
        ("B", Kind::Decision),
    ]
    .into_iter()
    .enumerate()
    {
        let mut m = memory(project, &format!("texto{i}"), json!({}));
        m.kind = kind;
        m.updated_at = format!("2026-01-0{}T00:00:00+00:00", i + 1);
        store.insert_memory(&m, &[(m.content.clone(), emb(4))])?;
        ids.push(m.id);
    }
    let all = store.list_memories(&ListFilter::default())?;
    assert_eq!(
        all.iter().map(|m| m.id.clone()).collect::<Vec<_>>(),
        vec![ids[2].clone(), ids[1].clone(), ids[0].clone()]
    );
    let a = store.list_memories(&ListFilter {
        project_id: Some("A".into()),
        ..Default::default()
    })?;
    assert_eq!(a.len(), 2);
    let dec = store.list_memories(&ListFilter {
        kind: Some(Kind::Decision),
        ..Default::default()
    })?;
    assert_eq!(dec.len(), 2);
    let limited = store.list_memories(&ListFilter {
        project_id: Some("A".into()),
        kind: Some(Kind::Decision),
        limit: Some(1),
    })?;
    assert_eq!(limited.len(), 1);
    assert_eq!(limited[0].id, ids[1]);
    assert!(store.content_exists("A", "texto0")?);
    assert!(!store.content_exists("B", "texto0")?);
    Ok(())
}

#[test]
fn kind_parse_lists_valid_values() {
    let err = Kind::parse("nota").err().map(|e| e.to_string());
    assert!(err
        .as_deref()
        .is_some_and(|t| t.contains("project, decision, gotcha, command o preference")));
    assert_eq!(Kind::parse("gotcha").ok(), Some(Kind::Gotcha));
}

#[test]
fn rows_written_by_v1_binary_are_readable() -> Result<(), TestError> {
    let (dir, store) = temp_store("test-hash", 4)?;
    let conn = rusqlite::Connection::open(dir.path().join("nested").join("memory.db"))?;
    // Same column list an older binary uses: no kind, no updated_at (stays NULL).
    conn.execute(
        "INSERT INTO memories(id, project_id, content, metadata, created_at) VALUES ('old','A','viejo','{}','2026-01-01T00:00:00+00:00')",
        [],
    )?;
    let blob: Vec<u8> = [0.5_f32; 4].iter().flat_map(|f| f.to_le_bytes()).collect();
    conn.execute(
        "INSERT INTO chunks(memory_id, project_id, ord, text, embedding) VALUES ('old','A',0,'viejo',?1)",
        rusqlite::params![blob],
    )?;
    let m = store.get_memory("old")?.ok_or("missing")?;
    assert_eq!(m.updated_at, m.created_at);
    let listed = store.list_memories(&ListFilter {
        project_id: Some("A".into()),
        kind: None,
        limit: None,
    })?;
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].updated_at, listed[0].created_at);
    let chunks = store.project_chunks("A")?;
    assert_eq!(chunks.len(), 1);
    assert_eq!(chunks[0].updated_at, chunks[0].created_at);
    Ok(())
}

#[test]
fn migration_tolerates_malformed_metadata() -> Result<(), TestError> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("memory.db");
    create_v1_db(&path)?;
    let conn = rusqlite::Connection::open(&path)?;
    conn.execute(
        "INSERT INTO memories(id, project_id, content, metadata, created_at) VALUES ('bad','A','roto','not json','2026-02-01T00:00:00+00:00')",
        [],
    )?;
    drop(conn);
    let store = Store::open(&path, "test-hash", 4)?;
    assert_eq!(
        store.get_memory("bad")?.ok_or("missing")?.kind,
        Kind::Project
    );
    Ok(())
}

#[test]
fn open_existing_migrates_v1_database() -> Result<(), TestError> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("memory.db");
    create_v1_db(&path)?;
    let store = Store::open_existing(&path, Duration::from_millis(500))?.ok_or("none")?;
    assert_eq!(store.schema_version()?, 2);
    assert_eq!(
        store.get_memory("m0")?.ok_or("missing")?.kind,
        Kind::Decision
    );
    Ok(())
}

fn user_version(path: &std::path::Path) -> Result<i64, TestError> {
    let conn = rusqlite::Connection::open(path)?;
    Ok(conn.pragma_query_value(None, "user_version", |r| r.get(0))?)
}

fn file_names(dir: &std::path::Path) -> Result<Vec<String>, TestError> {
    let mut names: Vec<String> = std::fs::read_dir(dir)?
        .map(|e| e.map(|e| e.file_name().to_string_lossy().into_owned()))
        .collect::<Result<_, _>>()?;
    names.sort();
    Ok(names)
}

#[test]
fn migration_backs_up_the_v1_database_first() -> Result<(), TestError> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("memory.db");
    create_v1_db(&path)?;
    let store = Store::open(&path, "test-hash", 4)?;
    assert_eq!(store.schema_version()?, 2);
    drop(store);

    let backup = dir.path().join("memory.db.v1.bak");
    assert_eq!(user_version(&backup)?, 1);
    let conn = rusqlite::Connection::open(&backup)?;
    let memories: i64 = conn.query_row("SELECT count(*) FROM memories", [], |r| r.get(0))?;
    let chunks: i64 = conn.query_row("SELECT count(*) FROM chunks", [], |r| r.get(0))?;
    assert_eq!((memories, chunks), (3, 3));
    // La copia es de antes de migrar: no tiene las columnas nuevas.
    assert!(conn.prepare("SELECT kind FROM memories").is_err());
    drop(conn);
    assert!(
        !file_names(dir.path())?.iter().any(|n| n.ends_with(".tmp")),
        "{:?}",
        file_names(dir.path())?
    );
    Ok(())
}

#[test]
fn open_existing_backs_up_before_migrating() -> Result<(), TestError> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("memory.db");
    create_v1_db(&path)?;
    let store = Store::open_existing(&path, Duration::from_millis(500))?.ok_or("none")?;
    assert_eq!(store.schema_version()?, 2);
    drop(store);
    assert_eq!(user_version(&dir.path().join("memory.db.v1.bak"))?, 1);
    Ok(())
}

#[test]
fn no_backup_without_a_migration() -> Result<(), TestError> {
    let (dir, store) = temp_store("test-hash", 4)?;
    drop(store);
    let path = dir.path().join("nested").join("memory.db");
    drop(Store::open(&path, "test-hash", 4)?);
    drop(Store::open_existing(&path, Duration::from_millis(500))?);
    let names = file_names(&dir.path().join("nested"))?;
    assert!(!names.iter().any(|n| n.ends_with(".bak")), "{names:?}");
    Ok(())
}

#[test]
fn stale_backup_is_replaced_by_a_fresh_one() -> Result<(), TestError> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("memory.db");
    create_v1_db(&path)?;
    let backup = dir.path().join("memory.db.v1.bak");
    std::fs::write(&backup, "copia vieja de un intento anterior")?;
    drop(Store::open(&path, "test-hash", 4)?);
    assert_eq!(user_version(&backup)?, 1);
    Ok(())
}

#[test]
fn concurrent_migration_backs_up_the_old_schema() -> Result<(), TestError> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("memory.db");
    create_v1_db(&path)?;
    let handles: Vec<_> = (0..4)
        .map(|_| {
            let path = path.clone();
            std::thread::spawn(move || -> Result<i64, String> {
                let store = Store::open(&path, "test-hash", 4).map_err(|e| e.to_string())?;
                store.schema_version().map_err(|e| e.to_string())
            })
        })
        .collect();
    for h in handles {
        assert_eq!(h.join().map_err(|_| "thread panicked")??, 2);
    }
    assert_eq!(user_version(&dir.path().join("memory.db.v1.bak"))?, 1);
    Ok(())
}

#[test]
fn database_from_a_newer_version_is_refused_untouched() -> Result<(), TestError> {
    let (dir, store) = temp_store("test-hash", 4)?;
    drop(store);
    let path = dir.path().join("nested").join("memory.db");
    {
        let conn = rusqlite::Connection::open(&path)?;
        conn.pragma_update(None, "user_version", 3)?;
    }
    match Store::open(&path, "test-hash", 4) {
        Err(MemoryError::Storage(msg)) => {
            assert!(msg.contains("v3"), "{msg}");
            assert!(msg.contains("actualiza memory-tool"), "{msg}");
        }
        other => panic!("esperaba Storage, llegó {:?}", other.map(|_| ())),
    }
    assert!(matches!(
        Store::open_existing(&path, Duration::from_millis(500)),
        Err(MemoryError::Storage(_))
    ));
    assert_eq!(user_version(&path)?, 3);
    let names = file_names(&dir.path().join("nested"))?;
    assert!(!names.iter().any(|n| n.ends_with(".bak")), "{names:?}");
    Ok(())
}

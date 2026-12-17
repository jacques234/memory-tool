mod common;

use common::{memory, temp_store, TestError};
use memory_tool::domain::error::MemoryError;
use memory_tool::infrastructure::store::Store;
use serde_json::json;

fn emb(dim: usize) -> Vec<f32> {
    vec![0.5; dim]
}

#[test]
fn open_creates_schema_and_records_model() -> Result<(), TestError> {
    let (dir, store) = temp_store("test-hash", 4)?;
    assert_eq!(store.schema_version()?, 1);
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

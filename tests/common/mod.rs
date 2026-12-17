#![allow(dead_code)]

use memory_tool::domain::error::MemoryError;
use memory_tool::domain::models::Memory;
use memory_tool::infrastructure::store::Store;
use serde_json::Value;

pub type TestError = Box<dyn std::error::Error>;

/// Store in a fresh temp dir (nested folder that does not exist yet).
pub fn temp_store(model: &str, dim: usize) -> Result<(tempfile::TempDir, Store), TestError> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("nested").join("memory.db");
    let store = Store::open(&path, model, dim).map_err(|e: MemoryError| e.to_string())?;
    Ok((dir, store))
}

pub fn memory(project: &str, content: &str, metadata: Value) -> Memory {
    Memory {
        id: uuid::Uuid::new_v4().to_string(),
        project_id: project.to_string(),
        content: content.to_string(),
        metadata,
        created_at: chrono::Utc::now().to_rfc3339(),
    }
}

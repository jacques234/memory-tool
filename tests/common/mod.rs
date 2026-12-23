#![allow(dead_code)]

use memory_tool::domain::error::MemoryError;
use memory_tool::domain::models::{Kind, Memory};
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
    let now = chrono::Utc::now().to_rfc3339();
    Memory {
        id: uuid::Uuid::new_v4().to_string(),
        project_id: project.to_string(),
        kind: Kind::Project,
        content: content.to_string(),
        metadata,
        created_at: now.clone(),
        updated_at: now,
        ..Default::default()
    }
}

use memory_tool::domain::ports::{Embedder, Reranker};
use memory_tool::services::memory_service::MemoryService;
use memory_tool::services::ranking::SearchConfig;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

const HASH_DIM: usize = 64;

fn fnv(token: &str) -> usize {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in token.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x100000001b3);
    }
    (h % HASH_DIM as u64) as usize
}

fn hash_vector(text: &str) -> Vec<f32> {
    let mut v = vec![0.0_f32; HASH_DIM];
    for token in text
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
    {
        v[fnv(token)] += 1.0;
    }
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm == 0.0 {
        v[0] = 1.0;
    } else {
        v.iter_mut().for_each(|x| *x /= norm);
    }
    v
}

pub struct HashEmbedder;

impl Embedder for HashEmbedder {
    fn model_id(&self) -> &str {
        "test-hash"
    }
    fn dimension(&self) -> usize {
        HASH_DIM
    }
    fn embed_passages(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, MemoryError> {
        Ok(texts.iter().map(|t| hash_vector(t)).collect())
    }
    fn embed_query(&self, text: &str) -> Result<Vec<f32>, MemoryError> {
        Ok(hash_vector(text))
    }
}

/// Scores a document by the first script key it contains (0.5 otherwise) and
/// records every document it receives in `seen`.
pub struct ScriptedReranker {
    scores: HashMap<String, f32>,
    seen: Rc<RefCell<Vec<String>>>,
}

impl ScriptedReranker {
    pub fn new(scores: &[(&str, f32)]) -> (Self, Rc<RefCell<Vec<String>>>) {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let scores = scores.iter().map(|(k, v)| (k.to_string(), *v)).collect();
        (
            Self {
                scores,
                seen: Rc::clone(&seen),
            },
            seen,
        )
    }
}

impl Reranker for ScriptedReranker {
    fn rerank(&self, _query: &str, documents: &[String]) -> Result<Vec<f32>, MemoryError> {
        self.seen.borrow_mut().extend(documents.iter().cloned());
        Ok(documents
            .iter()
            .map(|d| {
                self.scores
                    .iter()
                    .find(|(k, _)| d.contains(k.as_str()))
                    .map_or(0.5, |(_, v)| *v)
            })
            .collect())
    }
}

pub struct FailingReranker;

impl Reranker for FailingReranker {
    fn rerank(&self, _query: &str, _documents: &[String]) -> Result<Vec<f32>, MemoryError> {
        Err(MemoryError::Model("fallo simulado".into()))
    }
}

pub fn service_with(
    reranker: Option<Box<dyn Reranker>>,
    config: SearchConfig,
) -> Result<(tempfile::TempDir, MemoryService), TestError> {
    let (dir, store) = temp_store("test-hash", HASH_DIM)?;
    Ok((
        dir,
        MemoryService::new(store, Box::new(HashEmbedder), reranker, config),
    ))
}

pub fn service(
    reranker: Option<Box<dyn Reranker>>,
) -> Result<(tempfile::TempDir, MemoryService), TestError> {
    service_with(
        reranker,
        SearchConfig {
            min_cosine: 0.3,
            ..Default::default()
        },
    )
}

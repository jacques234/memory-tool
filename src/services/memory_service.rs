use std::collections::HashMap;

use chrono::{DateTime, Utc};
use serde_json::{json, Value};

use crate::domain::error::MemoryError;
use crate::domain::models::{Kind, Memory, SearchHit};
use crate::domain::ports::{Embedder, Reranker};
use crate::infrastructure::store::{ChunkRow, Store};
use crate::services::chunking::split_into_chunks;
use crate::services::lexical::{clean_lexical_query, fts_match_expression};
use crate::services::metadata::json_contains;
pub use crate::services::ranking::SearchConfig;
use crate::services::ranking::{is_discarded_decision, recency_decay, rrf_fuse};

pub const MAX_LIMIT: usize = 50;
const CANDIDATES_PER_LIST: usize = 50;

pub struct NewMemory<'a> {
    pub project_id: &'a str,
    pub content: &'a str,
    pub kind: Kind,
    pub metadata: Option<Value>,
    pub force: bool,
}

#[derive(Debug, Clone)]
pub struct DuplicateOf {
    pub memory: Memory,
    pub similarity: f32,
}

#[derive(Debug, Clone)]
pub enum StoreOutcome {
    Stored(Memory),
    Duplicate(DuplicateOf),
}

#[derive(Debug, Clone, Default)]
pub struct MemoryChanges {
    pub content: Option<String>,
    pub kind: Option<Kind>,
    pub metadata: Option<Value>,
}

#[derive(Debug, Clone, Default)]
pub struct SearchFilter {
    pub metadata: Option<Value>,
    pub kind: Option<Kind>,
}

pub struct MemoryService {
    store: Store,
    embedder: Box<dyn Embedder>,
    reranker: Option<Box<dyn Reranker>>,
    config: SearchConfig,
}

fn age_days(timestamp: &str, now: DateTime<Utc>) -> f64 {
    DateTime::parse_from_rfc3339(timestamp)
        .map(|t| (now - t.with_timezone(&Utc)).num_seconds() as f64 / 86_400.0)
        .unwrap_or(0.0)
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

impl MemoryService {
    pub fn new(
        store: Store,
        embedder: Box<dyn Embedder>,
        reranker: Option<Box<dyn Reranker>>,
        config: SearchConfig,
    ) -> Self {
        Self {
            store,
            embedder,
            reranker,
            config,
        }
    }

    pub fn store(&mut self, new: NewMemory<'_>) -> Result<StoreOutcome, MemoryError> {
        self.store_at(new, Utc::now())
    }

    pub fn store_at(
        &mut self,
        new: NewMemory<'_>,
        at: DateTime<Utc>,
    ) -> Result<StoreOutcome, MemoryError> {
        if new.project_id.trim().is_empty() {
            return Err(MemoryError::InvalidInput(
                "project_id no puede estar vacío".into(),
            ));
        }
        if new.content.trim().is_empty() {
            return Err(MemoryError::InvalidInput(
                "content no puede estar vacío".into(),
            ));
        }
        let metadata = new.metadata.unwrap_or_else(|| json!({}));
        if !metadata.is_object() {
            return Err(MemoryError::InvalidInput(
                "metadata debe ser un objeto JSON".into(),
            ));
        }
        let chunks = self.embed_chunks(new.content)?;
        if !new.force {
            if let Some(duplicate) = self.find_duplicate(new.project_id, &chunks)? {
                return Ok(StoreOutcome::Duplicate(duplicate));
            }
        }
        let memory = Memory {
            id: uuid::Uuid::new_v4().to_string(),
            project_id: new.project_id.to_string(),
            kind: new.kind,
            content: new.content.to_string(),
            metadata,
            created_at: at.to_rfc3339(),
            updated_at: at.to_rfc3339(),
        };
        self.store.insert_memory(&memory, &chunks)?;
        Ok(StoreOutcome::Stored(memory))
    }

    pub fn update(&mut self, id: &str, changes: MemoryChanges) -> Result<Memory, MemoryError> {
        if changes.content.is_none() && changes.kind.is_none() && changes.metadata.is_none() {
            return Err(MemoryError::InvalidInput(
                "indica al menos un cambio: content, kind o metadata".into(),
            ));
        }
        if changes
            .content
            .as_ref()
            .is_some_and(|c| c.trim().is_empty())
        {
            return Err(MemoryError::InvalidInput(
                "content no puede estar vacío".into(),
            ));
        }
        if changes.metadata.as_ref().is_some_and(|m| !m.is_object()) {
            return Err(MemoryError::InvalidInput(
                "metadata debe ser un objeto JSON".into(),
            ));
        }
        let mut memory = self
            .store
            .get_memory(id)?
            .ok_or_else(|| MemoryError::InvalidInput(format!("no existe la memoria {id}")))?;
        let mut chunks = None;
        if let Some(content) = changes.content {
            chunks = Some(self.embed_chunks(&content)?);
            memory.content = content;
        }
        if let Some(kind) = changes.kind {
            memory.kind = kind;
        }
        if let Some(metadata) = changes.metadata {
            memory.metadata = metadata;
        }
        memory.updated_at = Utc::now().to_rfc3339();
        self.store.update_memory(&memory, chunks.as_deref())?;
        Ok(memory)
    }

    /// Stores a memory exported elsewhere with all its fields as given.
    /// Returns `false` (writing nothing) when its id or content already exist.
    pub fn import_memory(&mut self, memory: Memory) -> Result<bool, MemoryError> {
        if self.store.get_memory(&memory.id)?.is_some()
            || self
                .store
                .content_exists(&memory.project_id, &memory.content)?
        {
            return Ok(false);
        }
        let chunks = self.embed_chunks(&memory.content)?;
        self.store.insert_memory(&memory, &chunks)?;
        Ok(true)
    }

    fn embed_chunks(&self, content: &str) -> Result<Vec<(String, Vec<f32>)>, MemoryError> {
        let texts = split_into_chunks(content);
        let embeddings = self.embedder.embed_passages(&texts)?;
        if embeddings.len() != texts.len() {
            return Err(MemoryError::Model(
                "el embedder devolvió un número de vectores distinto al de chunks".into(),
            ));
        }
        Ok(texts.into_iter().zip(embeddings).collect())
    }

    /// The most similar memory of the project, if it reaches the threshold.
    /// Similarity of a memory is the best dot product over (new chunk, chunk) pairs.
    fn find_duplicate(
        &self,
        project_id: &str,
        chunks: &[(String, Vec<f32>)],
    ) -> Result<Option<DuplicateOf>, MemoryError> {
        let mut best: Option<(String, f32)> = None;
        for row in self.store.project_chunks(project_id)? {
            let similarity = chunks
                .iter()
                .map(|(_, e)| dot(e, &row.embedding))
                .fold(f32::MIN, f32::max);
            let improves = match &best {
                Some((id, s)) => similarity > *s || (similarity == *s && row.memory_id < *id),
                None => true,
            };
            if improves {
                best = Some((row.memory_id, similarity));
            }
        }
        match best {
            Some((id, similarity)) if similarity >= self.config.duplicate_threshold => Ok(self
                .store
                .get_memory(&id)?
                .map(|memory| DuplicateOf { memory, similarity })),
            _ => Ok(None),
        }
    }

    pub fn search(
        &self,
        project_id: &str,
        query: &str,
        limit: usize,
        filter: &SearchFilter,
    ) -> Result<Vec<SearchHit>, MemoryError> {
        if project_id.trim().is_empty() {
            return Err(MemoryError::InvalidInput(
                "project_id no puede estar vacío".into(),
            ));
        }
        if query.trim().is_empty() {
            return Err(MemoryError::InvalidInput(
                "query no puede estar vacía".into(),
            ));
        }
        if limit == 0 {
            return Err(MemoryError::InvalidInput(
                "limit debe ser al menos 1".into(),
            ));
        }
        let limit = limit.min(MAX_LIMIT);
        let query_vec = self.embedder.embed_query(query)?;

        let chunks: HashMap<i64, ChunkRow> = self
            .store
            .project_chunks(project_id)?
            .into_iter()
            .filter(|c| {
                filter
                    .metadata
                    .as_ref()
                    .is_none_or(|m| json_contains(&c.metadata, m))
                    && filter.kind.is_none_or(|k| k == c.kind)
            })
            .map(|c| (c.chunk_id, c))
            .collect();

        // Vector ranking (brute force cosine; vectors are normalized).
        let mut scored: Vec<(i64, f32)> = chunks
            .values()
            .map(|c| (c.chunk_id, dot(&query_vec, &c.embedding)))
            .filter(|(_, s)| *s >= self.config.min_cosine)
            .collect();
        scored.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        let vector_ids: Vec<i64> = scored
            .into_iter()
            .take(CANDIDATES_PER_LIST)
            .map(|(id, _)| id)
            .collect();

        // Lexical ranking.
        let lexical_ids: Vec<i64> = match fts_match_expression(&clean_lexical_query(query)) {
            Some(expr) => self
                .store
                .lexical_search(project_id, &expr, CANDIDATES_PER_LIST)?
                .into_iter()
                .filter(|id| chunks.contains_key(id))
                .collect(),
            None => Vec::new(),
        };

        // Fuse, then keep the best chunk of each memory. Chunks that state a
        // discarded decision are skipped, so their memory can still be
        // represented by its next-best chunk.
        let fused = rrf_fuse(&[&vector_ids, &lexical_ids]);
        let mut seen: Vec<&str> = Vec::new();
        let mut best: Vec<(&ChunkRow, f64)> = Vec::new();
        for (id, score) in fused {
            let Some(chunk) = chunks.get(&id) else {
                continue;
            };
            if seen.contains(&chunk.memory_id.as_str()) || is_discarded_decision(query, &chunk.text)
            {
                continue;
            }
            seen.push(chunk.memory_id.as_str());
            best.push((chunk, score));
        }
        best.truncate((limit * 3).max(10));

        let now = Utc::now();
        let cfg = &self.config;
        let reranked = self.reranker.as_ref().and_then(|reranker| {
            let docs: Vec<String> = best.iter().map(|(c, _)| c.text.clone()).collect();
            match reranker.rerank(query, &docs) {
                Ok(scores) if scores.len() == docs.len() => Some(scores),
                Ok(_) => {
                    eprintln!("re-ranker devolvió un número de scores inesperado; se omite");
                    None
                }
                Err(e) => {
                    eprintln!("re-ranker falló, se usa solo RRF: {e}");
                    None
                }
            }
        });

        let mut finals: Vec<(&ChunkRow, f64)> = match reranked {
            Some(scores) => best
                .iter()
                .zip(scores)
                .filter(|(_, s)| *s >= cfg.min_rerank_score)
                .map(|((c, _), s)| {
                    let decay =
                        recency_decay(age_days(&c.updated_at, now), cfg.recency_half_life_days);
                    (*c, f64::from(s) + cfg.recency_weight_rerank * decay)
                })
                .collect(),
            None => best
                .iter()
                .map(|(c, rrf)| {
                    let decay =
                        recency_decay(age_days(&c.updated_at, now), cfg.recency_half_life_days);
                    (*c, rrf + cfg.recency_weight_rrf * decay)
                })
                .collect(),
        };
        finals.sort_by(|a, b| b.1.total_cmp(&a.1));
        finals.truncate(limit);

        let ids: Vec<String> = finals.iter().map(|(c, _)| c.memory_id.clone()).collect();
        let mut memories: HashMap<String, Memory> = self
            .store
            .memories_by_ids(&ids)?
            .into_iter()
            .map(|m| (m.id.clone(), m))
            .collect();
        Ok(finals
            .into_iter()
            .filter_map(|(c, score)| {
                memories
                    .remove(&c.memory_id)
                    .map(|memory| SearchHit { memory, score })
            })
            .collect())
    }

    pub fn delete(&mut self, id: &str) -> Result<bool, MemoryError> {
        self.store.delete_memory(id)
    }
}

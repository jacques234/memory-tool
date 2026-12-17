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

pub struct MemoryService {
    store: Store,
    embedder: Box<dyn Embedder>,
    reranker: Option<Box<dyn Reranker>>,
    config: SearchConfig,
}

fn age_days(created_at: &str, now: DateTime<Utc>) -> f64 {
    DateTime::parse_from_rfc3339(created_at)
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

    pub fn store(
        &mut self,
        project_id: &str,
        content: &str,
        metadata: Option<Value>,
    ) -> Result<Memory, MemoryError> {
        self.store_at(project_id, content, metadata, Utc::now())
    }

    pub fn store_at(
        &mut self,
        project_id: &str,
        content: &str,
        metadata: Option<Value>,
        created_at: DateTime<Utc>,
    ) -> Result<Memory, MemoryError> {
        if project_id.trim().is_empty() {
            return Err(MemoryError::InvalidInput(
                "project_id no puede estar vacío".into(),
            ));
        }
        if content.trim().is_empty() {
            return Err(MemoryError::InvalidInput(
                "content no puede estar vacío".into(),
            ));
        }
        let metadata = metadata.unwrap_or_else(|| json!({}));
        if !metadata.is_object() {
            return Err(MemoryError::InvalidInput(
                "metadata debe ser un objeto JSON".into(),
            ));
        }
        let texts = split_into_chunks(content);
        let embeddings = self.embedder.embed_passages(&texts)?;
        if embeddings.len() != texts.len() {
            return Err(MemoryError::Model(
                "el embedder devolvió un número de vectores distinto al de chunks".into(),
            ));
        }
        let memory = Memory {
            id: uuid::Uuid::new_v4().to_string(),
            project_id: project_id.to_string(),
            kind: Kind::Project,
            content: content.to_string(),
            metadata,
            created_at: created_at.to_rfc3339(),
            updated_at: created_at.to_rfc3339(),
        };
        let chunks: Vec<(String, Vec<f32>)> = texts.into_iter().zip(embeddings).collect();
        self.store.insert_memory(&memory, &chunks)?;
        Ok(memory)
    }

    pub fn search(
        &self,
        project_id: &str,
        query: &str,
        limit: usize,
        metadata: Option<&Value>,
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
            .filter(|c| metadata.is_none_or(|m| json_contains(&c.metadata, m)))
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
                        recency_decay(age_days(&c.created_at, now), cfg.recency_half_life_days);
                    (*c, f64::from(s) + cfg.recency_weight_rerank * decay)
                })
                .collect(),
            None => best
                .iter()
                .map(|(c, rrf)| {
                    let decay =
                        recency_decay(age_days(&c.created_at, now), cfg.recency_half_life_days);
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

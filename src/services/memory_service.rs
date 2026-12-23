use std::collections::HashMap;

use chrono::{DateTime, Utc};
use serde_json::{json, Value};

use crate::domain::error::MemoryError;
use crate::domain::models::{Kind, Memory, SearchHit, Status, GLOBAL_PROJECT};
use crate::domain::ports::{Embedder, Reranker};
use crate::infrastructure::store::{ChunkRow, Store};
use crate::services::chunking::split_into_chunks;
use crate::services::lexical::{clean_lexical_query, fts_match_expression};
use crate::services::metadata::json_contains;
pub use crate::services::ranking::SearchConfig;
use crate::services::ranking::{recency_decay, rrf_fuse};

pub const MAX_LIMIT: usize = 50;
const CANDIDATES_PER_LIST: usize = 50;

pub struct NewMemory<'a> {
    pub project_id: &'a str,
    pub content: &'a str,
    pub kind: Kind,
    pub metadata: Option<Value>,
    pub force: bool,
    /// Id (or its first 8 characters) of the active memory this one replaces.
    pub supersedes: Option<&'a str>,
    /// The memory records an alternative that was turned down.
    pub rejected: bool,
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
    pub rejected: Option<bool>,
    /// Bring the memory back from the trash, or make a superseded one active.
    pub restore: bool,
    /// Move the memory out of its project so that it applies to all of them.
    pub make_global: bool,
}

#[derive(Debug, Clone, Default)]
pub struct SearchFilter {
    pub metadata: Option<Value>,
    pub kind: Option<Kind>,
    /// Also search the memories that were replaced by a newer one.
    pub include_superseded: bool,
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

/// The projects whose memories are visible from `project_id`: itself and the
/// global ones.
fn visible_projects(project_id: &str) -> Vec<&str> {
    if project_id == GLOBAL_PROJECT {
        vec![GLOBAL_PROJECT]
    } else {
        vec![project_id, GLOBAL_PROJECT]
    }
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
        let replaced = match new.supersedes {
            Some(old) => Some(self.replaceable(old, new.project_id)?),
            None => None,
        };
        let chunks = self.embed_chunks(new.content)?;
        if !new.force {
            let duplicate = self.find_duplicate(new.project_id, &chunks, replaced.as_deref())?;
            if let Some(duplicate) = duplicate {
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
            rejected: new.rejected,
            ..Default::default()
        };
        match replaced {
            Some(old) => self.store.insert_superseding(&memory, &chunks, &old)?,
            None => self.store.insert_memory(&memory, &chunks)?,
        }
        Ok(StoreOutcome::Stored(memory))
    }

    /// The memory `id` names: by its full id or by its first 8 characters.
    pub fn get(&self, id: &str) -> Result<Memory, MemoryError> {
        let missing = || MemoryError::InvalidInput(format!("no existe la memoria {id}"));
        let full = self.store.resolve_id(id)?.ok_or_else(missing)?;
        self.store.get_memory(&full)?.ok_or_else(missing)
    }

    /// Full id of the memory a new one may replace: active and in `project_id`.
    fn replaceable(&self, id: &str, project_id: &str) -> Result<String, MemoryError> {
        let old = self.get(id)?;
        if old.project_id != project_id && old.project_id == GLOBAL_PROJECT {
            return Err(MemoryError::InvalidInput(format!(
                "la memoria {} es global: para reemplazarla guarda la nueva con scope global",
                old.id
            )));
        }
        if old.project_id != project_id {
            return Err(MemoryError::InvalidInput(format!(
                "la memoria {} es del proyecto \"{}\", no de \"{project_id}\"",
                old.id, old.project_id
            )));
        }
        if old.status != Status::Active {
            return Err(MemoryError::InvalidInput(format!(
                "la memoria {} no está vigente ({}): solo se reemplaza una memoria vigente",
                old.id,
                old.status.as_str()
            )));
        }
        Ok(old.id)
    }

    pub fn update(&mut self, id: &str, changes: MemoryChanges) -> Result<Memory, MemoryError> {
        let edits = changes.content.is_some()
            || changes.kind.is_some()
            || changes.metadata.is_some()
            || changes.rejected.is_some()
            || changes.make_global;
        if !edits && !changes.restore {
            return Err(MemoryError::InvalidInput(
                "indica al menos un cambio: content, kind, metadata, rejected, restore o scope"
                    .into(),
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
        let mut memory = self.get(id)?;
        if changes.restore {
            memory.status = Status::Active;
            memory.superseded_by = None;
            memory.deleted_at = None;
        } else if memory.status == Status::Deleted {
            return Err(MemoryError::InvalidInput(format!(
                "la memoria {} está en la papelera: restáurala con restore: true",
                memory.id
            )));
        }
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
        if let Some(rejected) = changes.rejected {
            memory.rejected = rejected;
        }
        if changes.make_global {
            memory.project_id = GLOBAL_PROJECT.to_string();
        }
        if edits {
            memory.updated_at = Utc::now().to_rfc3339();
        }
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

    /// The most similar active memory visible from the project (its own and
    /// the global ones), if it reaches the threshold; `except` (the memory being replaced) is not considered.
    /// Similarity of a memory is the best dot product over (new chunk, chunk) pairs.
    fn find_duplicate(
        &self,
        project_id: &str,
        chunks: &[(String, Vec<f32>)],
        except: Option<&str>,
    ) -> Result<Option<DuplicateOf>, MemoryError> {
        let mut best: Option<(String, f32)> = None;
        for row in self.store.project_chunks(&visible_projects(project_id))? {
            if except == Some(row.memory_id.as_str()) {
                continue;
            }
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

        let with_history = filter.include_superseded;
        let projects = visible_projects(project_id);
        let rows = if with_history {
            self.store.project_chunks_with_history(&projects)?
        } else {
            self.store.project_chunks(&projects)?
        };
        let chunks: HashMap<i64, ChunkRow> = rows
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
            Some(expr) => {
                let ids = if with_history {
                    self.store
                        .lexical_search_with_history(&projects, &expr, CANDIDATES_PER_LIST)?
                } else {
                    self.store
                        .lexical_search(&projects, &expr, CANDIDATES_PER_LIST)?
                };
                ids.into_iter()
                    .filter(|id| chunks.contains_key(id))
                    .collect()
            }
            None => Vec::new(),
        };

        // Fuse, then keep the best chunk of each memory.
        let fused = rrf_fuse(&[&vector_ids, &lexical_ids]);
        let mut seen: Vec<&str> = Vec::new();
        let mut best: Vec<(&ChunkRow, f64)> = Vec::new();
        for (id, score) in fused {
            let Some(chunk) = chunks.get(&id) else {
                continue;
            };
            if seen.contains(&chunk.memory_id.as_str()) {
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
        // A rejected alternative never comes before an accepted memory: both
        // models score "we turned X down for the payments queue" as a strong
        // answer to "what do we use for the payments queue?".
        finals.sort_by(|a, b| a.0.rejected.cmp(&b.0.rejected).then(b.1.total_cmp(&a.1)));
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

    /// Sends a memory to the trash. `false` when it does not exist or is
    /// already there.
    pub fn delete(&mut self, id: &str) -> Result<bool, MemoryError> {
        let Some(full) = self.store.resolve_id(id)? else {
            return Ok(false);
        };
        let Some(mut memory) = self.store.get_memory(&full)? else {
            return Ok(false);
        };
        if memory.status == Status::Deleted {
            return Ok(false);
        }
        memory.status = Status::Deleted;
        memory.deleted_at = Some(Utc::now().to_rfc3339());
        self.store.update_memory(&memory, None)?;
        Ok(true)
    }

    /// Erases a memory for good, whatever its status. `false` when it does not exist.
    pub fn purge(&mut self, id: &str) -> Result<bool, MemoryError> {
        match self.store.resolve_id(id)? {
            Some(full) => self.store.delete_memory(&full),
            None => Ok(false),
        }
    }
}

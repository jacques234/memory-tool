use crate::{
    domain::models::MemoryRecord,
    infrastructure::{database, ollama_client::OllamaClient},
    AppState,
};
use serde_json::Value;
use sqlx::PgPool;

#[derive(Debug)]
pub enum MemoryServiceError {
    InvalidInput(&'static str),
    Ollama(String),
    Database(String),
}

pub struct MemoryService {
    pool: PgPool,
    ollama: OllamaClient,
}

impl MemoryService {
    pub fn new(state: &AppState) -> Self {
        Self {
            pool: state.pool.clone(),
            ollama: state.ollama.clone(),
        }
    }

    pub async fn store(
        &self,
        project_id: &str,
        content: &str,
        metadata: Option<Value>,
    ) -> Result<MemoryRecord, MemoryServiceError> {
        validate_project_id(project_id)?;
        validate_text(content, "content must not be empty")?;
        let embedding = self
            .ollama
            .generate_embedding(content)
            .await
            .map_err(|error| MemoryServiceError::Ollama(error.to_string()))?;
        let metadata = metadata.unwrap_or_else(|| serde_json::json!({}));
        let parent = database::store_memory(&self.pool, project_id, content, &embedding, &metadata)
            .await
            .map_err(|error| MemoryServiceError::Database(error.to_string()))?;

        let chunks = split_into_chunks(content);
        if chunks.len() >= 2 {
            for chunk in chunks {
                let chunk_embedding = self
                    .ollama
                    .generate_embedding(&chunk)
                    .await
                    .map_err(|error| MemoryServiceError::Ollama(error.to_string()))?;
                database::store_child_memory(
                    &self.pool,
                    parent.id,
                    project_id,
                    &chunk,
                    &chunk_embedding,
                    &metadata,
                )
                .await
                .map_err(|error| MemoryServiceError::Database(error.to_string()))?;
            }
        }

        Ok(parent)
    }

    pub async fn search(
        &self,
        project_id: &str,
        query: &str,
        limit: i64,
        metadata: Option<Value>,
    ) -> Result<Vec<MemoryRecord>, MemoryServiceError> {
        validate_project_id(project_id)?;
        validate_text(query, "query must not be empty")?;
        let embedding = self
            .ollama
            .generate_embedding(query)
            .await
            .map_err(|error| MemoryServiceError::Ollama(error.to_string()))?;

        let requested_limit = limit.max(0) as usize;
        let candidate_limit = limit.saturating_add(2).clamp(3, 5);
        let candidates = database::search_hybrid(
            &self.pool,
            project_id,
            query,
            &embedding,
            candidate_limit,
            metadata.as_ref(),
        )
        .await
        .map_err(|error| MemoryServiceError::Database(error.to_string()))?;

        if candidates.len() <= 1 {
            return Ok(candidates.into_iter().take(requested_limit).collect());
        }

        let snippets: Vec<String> = candidates
            .iter()
            .map(|record| record.content.chars().take(180).collect::<String>())
            .collect();
        let doc_refs: Vec<&str> = snippets.iter().map(String::as_str).collect();
        let any_discarded = candidates
            .iter()
            .any(|record| is_discarded_decision(query, &record.content));

        match self.ollama.rerank_documents(query, &doc_refs).await {
            Ok(scores) if !scores.is_empty() || any_discarded => {
                const MIN_RERANK_SCORE: f64 = 3.0;
                let mut scored_candidates: Vec<(usize, f64, MemoryRecord)> = candidates
                    .into_iter()
                    .enumerate()
                    .filter_map(|(idx, record)| {
                        let raw_score = scores
                            .iter()
                            .find(|(scored_idx, _)| *scored_idx == idx)
                            .map(|(_, s)| *s)
                            .unwrap_or(5.0);
                        let score = if is_discarded_decision(query, &record.content) {
                            raw_score.min(1.0)
                        } else if any_discarded {
                            raw_score.max(8.0)
                        } else {
                            raw_score
                        };
                        if score >= MIN_RERANK_SCORE {
                            Some((idx, score, record))
                        } else {
                            None
                        }
                    })
                    .collect();

                scored_candidates.sort_by(|a, b| {
                    let tier_a = (a.1 / 2.5).floor() as i32;
                    let tier_b = (b.1 / 2.5).floor() as i32;
                    tier_b.cmp(&tier_a).then_with(|| a.0.cmp(&b.0))
                });

                Ok(scored_candidates
                    .into_iter()
                    .take(requested_limit)
                    .map(|(_, _, record)| record)
                    .collect())
            }
            Ok(_) | Err(_) => Ok(candidates
                .into_iter()
                .filter(|record| !any_discarded || !is_discarded_decision(query, &record.content))
                .take(requested_limit)
                .collect()),
        }
    }
}

fn is_discarded_decision(query: &str, content: &str) -> bool {
    const NEGATION_MARKERS: &[&str] = &[
        "descartamos",
        "descartado",
        "descartada",
        "se descartó",
        "rechazamos",
        "rechazado",
        "rechazada",
        "se rechazó",
        "no usaremos",
        "no se usará",
        "no se usarán",
        "no usamos",
    ];
    let q_lower = query.to_lowercase();
    if NEGATION_MARKERS
        .iter()
        .any(|marker| q_lower.contains(marker))
    {
        return false;
    }
    let c_lower = content.to_lowercase();
    NEGATION_MARKERS
        .iter()
        .any(|marker| c_lower.contains(marker))
}

fn validate_project_id(project_id: &str) -> Result<(), MemoryServiceError> {
    if project_id.trim().is_empty() {
        return Err(MemoryServiceError::InvalidInput(
            "project_id must not be empty",
        ));
    }
    Ok(())
}

fn validate_text(text: &str, message: &'static str) -> Result<(), MemoryServiceError> {
    if text.trim().is_empty() {
        return Err(MemoryServiceError::InvalidInput(message));
    }
    Ok(())
}

fn split_into_chunks(content: &str) -> Vec<String> {
    let normalized = content.replace("\r\n", "\n");
    let raw_paragraphs: Vec<&str> = if normalized.contains("\n\n") {
        normalized.split("\n\n").collect()
    } else if normalized.len() > 300 && normalized.contains('\n') {
        normalized.lines().collect()
    } else {
        vec![normalized.as_str()]
    };

    let mut merged_paragraphs: Vec<String> = Vec::new();
    for p in raw_paragraphs {
        let trimmed = p.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(last) = merged_paragraphs.last_mut() {
            if last.len() < 80 {
                last.push_str("\n\n");
                last.push_str(trimmed);
                continue;
            }
        }
        merged_paragraphs.push(trimmed.to_string());
    }

    if merged_paragraphs.len() >= 2 {
        if let Some(last) = merged_paragraphs.last() {
            if last.len() < 80 {
                let last_val = merged_paragraphs.pop().unwrap_or_default();
                if let Some(prev) = merged_paragraphs.last_mut() {
                    prev.push_str("\n\n");
                    prev.push_str(&last_val);
                }
            }
        }
    }

    let mut chunks = Vec::new();
    for paragraph in merged_paragraphs {
        let trimmed = paragraph.trim();
        if trimmed.len() <= 400 {
            chunks.push(trimmed.to_string());
        } else {
            let mut current = String::new();
            for sentence in trimmed.split_inclusive(". ") {
                if !current.is_empty() && current.len() + sentence.len() > 400 {
                    chunks.push(current.trim().to_string());
                    current.clear();
                }
                current.push_str(sentence);
            }
            if !current.trim().is_empty() {
                chunks.push(current.trim().to_string());
            }
        }
    }
    chunks
}

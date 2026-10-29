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
        database::store_memory(&self.pool, project_id, content, &embedding, &metadata)
            .await
            .map_err(|error| MemoryServiceError::Database(error.to_string()))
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
        database::search_hybrid(
            &self.pool,
            project_id,
            query,
            &embedding,
            limit,
            metadata.as_ref(),
        )
        .await
        .map_err(|error| MemoryServiceError::Database(error.to_string()))
    }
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

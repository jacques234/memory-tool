use crate::{
    domain::models::MemoryRecord,
    services::memory_service::{MemoryService, MemoryServiceError},
    AppState,
};
use axum::{
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Deserialize)]
pub struct StoreRequest {
    project_id: String,
    content: String,
    metadata: Option<Value>,
}

#[derive(Deserialize)]
pub struct SearchRequest {
    project_id: String,
    query: String,
    #[serde(default = "default_limit")]
    limit: i64,
    metadata: Option<Value>,
}

fn default_limit() -> i64 {
    10
}

pub async fn store_memory(
    State(state): State<AppState>,
    Json(request): Json<StoreRequest>,
) -> Result<(StatusCode, Json<MemoryRecord>), Response> {
    let service = MemoryService::new(&state);
    match service
        .store(&request.project_id, &request.content, request.metadata)
        .await
    {
        Ok(record) => Ok((StatusCode::CREATED, Json(record))),
        Err(error) => Err(map_error(error)),
    }
}

pub async fn search_memory(
    State(state): State<AppState>,
    Json(request): Json<SearchRequest>,
) -> Result<(StatusCode, Json<Vec<MemoryRecord>>), Response> {
    let service = MemoryService::new(&state);
    match service
        .search(
            &request.project_id,
            &request.query,
            request.limit,
            request.metadata,
        )
        .await
    {
        Ok(records) => Ok((StatusCode::OK, Json(records))),
        Err(error) => Err(map_error(error)),
    }
}

fn map_error(error: MemoryServiceError) -> Response {
    let (status, message) = match error {
        MemoryServiceError::InvalidInput(message) => (StatusCode::BAD_REQUEST, message.to_string()),
        MemoryServiceError::Ollama(message) => (StatusCode::BAD_GATEWAY, message),
        MemoryServiceError::Database(message) => (StatusCode::INTERNAL_SERVER_ERROR, message),
    };
    (status, Json(json!({"error": message}))).into_response()
}

pub mod domain;
pub mod infrastructure;
pub mod mcp;
pub mod routes;
pub mod services;

use axum::Router;
use infrastructure::ollama_client::OllamaClient;
use sqlx::PgPool;

#[derive(Clone)]
pub struct AppState {
    pub pool: PgPool,
    pub ollama: OllamaClient,
}

impl AppState {
    pub fn new(pool: PgPool, ollama: OllamaClient) -> Self {
        Self { pool, ollama }
    }
}

pub fn router(state: AppState) -> Router {
    Router::new()
        .route(
            "/memory/store",
            axum::routing::post(routes::memory::store_memory),
        )
        .route(
            "/memory/search",
            axum::routing::post(routes::memory::search_memory),
        )
        .with_state(state)
}

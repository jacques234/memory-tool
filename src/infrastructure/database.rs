use crate::domain::models::MemoryRecord;
use pgvector::Vector;
use serde_json::Value;
use sqlx::{postgres::PgRow, PgPool, Row};

pub type Error = Box<dyn std::error::Error + Send + Sync>;

pub async fn store_memory(
    pool: &PgPool,
    content: &str,
    embedding: &[f32],
    metadata: &Value,
) -> Result<MemoryRecord, Error> {
    let row = sqlx::query(
        "INSERT INTO agent_memory (project_id, content, embedding, metadata) VALUES ('default', $1, $2, $3) RETURNING id, project_id, content, embedding, metadata",
    )
    .bind(content)
    .bind(Vector::from(embedding.to_vec()))
    .bind(metadata)
    .fetch_one(pool)
    .await?;

    memory_from_row(row)
}

pub async fn search_similar(
    pool: &PgPool,
    embedding: &[f32],
    limit: i64,
) -> Result<Vec<MemoryRecord>, Error> {
    let rows = sqlx::query(
        "SELECT id, project_id, content, embedding, metadata FROM agent_memory ORDER BY embedding <=> $1 LIMIT $2",
    )
    .bind(Vector::from(embedding.to_vec()))
    .bind(limit)
    .fetch_all(pool)
    .await?;

    rows.into_iter().map(memory_from_row).collect()
}

fn memory_from_row(row: PgRow) -> Result<MemoryRecord, Error> {
    Ok(MemoryRecord {
        id: row.try_get("id")?,
        project_id: row.try_get("project_id")?,
        content: row.try_get("content")?,
        embedding: row.try_get::<Vector, _>("embedding")?.to_vec(),
        metadata: row.try_get("metadata")?,
    })
}

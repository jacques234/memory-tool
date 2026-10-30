use crate::domain::models::MemoryRecord;
use pgvector::Vector;
use serde_json::Value;
use sqlx::{postgres::PgRow, PgPool, Row};
use uuid::Uuid;

pub type Error = Box<dyn std::error::Error + Send + Sync>;

pub async fn store_memory(
    pool: &PgPool,
    project_id: &str,
    content: &str,
    embedding: &[f32],
    metadata: &Value,
) -> Result<MemoryRecord, Error> {
    let row = sqlx::query(
        "INSERT INTO agent_memory (project_id, content, embedding, metadata) VALUES ($1, $2, $3, $4) RETURNING id, project_id, content, embedding, metadata",
    )
    .bind(project_id)
    .bind(content)
    .bind(Vector::from(embedding.to_vec()))
    .bind(metadata)
    .fetch_one(pool)
    .await?;

    memory_from_row(row)
}

pub async fn store_child_memory(
    pool: &PgPool,
    parent_id: Uuid,
    project_id: &str,
    content: &str,
    embedding: &[f32],
    metadata: &Value,
) -> Result<MemoryRecord, Error> {
    let row = sqlx::query(
        "INSERT INTO agent_memory (parent_id, project_id, content, embedding, metadata) VALUES ($1, $2, $3, $4, $5) RETURNING id, project_id, content, embedding, metadata",
    )
    .bind(parent_id)
    .bind(project_id)
    .bind(content)
    .bind(Vector::from(embedding.to_vec()))
    .bind(metadata)
    .fetch_one(pool)
    .await?;

    memory_from_row(row)
}

const MAX_COSINE_DISTANCE: f64 = 0.42;

pub async fn search_similar(
    pool: &PgPool,
    project_id: &str,
    embedding: &[f32],
    limit: i64,
    metadata_filter: Option<&Value>,
) -> Result<Vec<MemoryRecord>, Error> {
    let rows = sqlx::query(
        "SELECT id, project_id, content, embedding, metadata FROM agent_memory WHERE project_id = $1 AND ($4::jsonb IS NULL OR metadata @> $4) ORDER BY embedding <=> $2 LIMIT $3",
    )
    .bind(project_id)
    .bind(Vector::from(embedding.to_vec()))
    .bind(limit)
    .bind(metadata_filter)
    .fetch_all(pool)
    .await?;

    rows.into_iter().map(memory_from_row).collect()
}

pub async fn search_hybrid(
    pool: &PgPool,
    project_id: &str,
    query_text: &str,
    embedding: &[f32],
    limit: i64,
    metadata_filter: Option<&Value>,
) -> Result<Vec<MemoryRecord>, Error> {
    let cleaned_query = clean_lexical_query(query_text);
    let rows = sqlx::query(
        r#"
        WITH params AS (
            SELECT
                CASE
                    WHEN plainto_tsquery('spanish', $2)::text <> ''
                        THEN replace(plainto_tsquery('spanish', $2)::text, ' & ', ' | ')::tsquery
                    ELSE replace(plainto_tsquery('simple', $2)::text, ' & ', ' | ')::tsquery
                END AS ts_q_or,
                CASE
                    WHEN plainto_tsquery('spanish', $2)::text <> ''
                        THEN plainto_tsquery('spanish', $2)
                    ELSE plainto_tsquery('simple', $2)
                END AS ts_q_and
        ),
        semantic AS (
            SELECT
                COALESCE(parent_id, id) AS id,
                ROW_NUMBER() OVER (ORDER BY MIN(embedding <=> $3)) AS sem_rank,
                MIN(embedding <=> $3) AS distance
            FROM agent_memory
            WHERE project_id = $1
              AND ($5::jsonb IS NULL OR metadata @> $5)
              AND (embedding <=> $3) <= $6
            GROUP BY COALESCE(parent_id, id)
        ),
        lexical_raw AS (
            SELECT
                COALESCE(m.parent_id, m.id) AS id,
                MAX(ts_rank_cd(
                    to_tsvector('spanish', m.content) || to_tsvector('simple', m.content),
                    p.ts_q_or
                )) AS lex_score,
                BOOL_OR(
                    p.ts_q_and <> ''::tsquery
                    AND (to_tsvector('spanish', m.content) || to_tsvector('simple', m.content)) @@ p.ts_q_and
                ) AS matches_all_terms
            FROM agent_memory m
            CROSS JOIN params p
            WHERE m.project_id = $1
              AND ($5::jsonb IS NULL OR m.metadata @> $5)
              AND p.ts_q_or <> ''::tsquery
              AND (to_tsvector('spanish', m.content) || to_tsvector('simple', m.content)) @@ p.ts_q_or
            GROUP BY COALESCE(m.parent_id, m.id)
        ),
        lexical AS (
            SELECT
                r.id,
                r.lex_score,
                r.matches_all_terms,
                ROW_NUMBER() OVER (ORDER BY r.lex_score DESC) AS lex_rank
            FROM lexical_raw r
            CROSS JOIN params p
            WHERE r.matches_all_terms OR (numnode(p.ts_q_or) < 5 AND r.lex_score >= 0.1) OR r.lex_score >= 0.2
        ),
        fused AS (
            SELECT
                COALESCE(s.id, l.id) AS id,
                COALESCE(1.0 / (60.0 + s.sem_rank), 0.0) + COALESCE(1.0 / (60.0 + l.lex_rank), 0.0) AS rrf_score,
                s.distance
            FROM semantic s
            FULL OUTER JOIN lexical l ON s.id = l.id
            WHERE s.distance <= 0.34 OR l.id IS NOT NULL
        )
        SELECT m.id, m.project_id, m.content, m.embedding, m.metadata
        FROM fused f
        JOIN agent_memory m ON m.id = f.id
        ORDER BY
            (f.rrf_score + (0.005 / (1.0 + GREATEST(EXTRACT(EPOCH FROM (now() - m.created_at)) / 86400.0, 0.0) / 30.0))) DESC,
            f.distance ASC NULLS LAST,
            m.created_at DESC
        LIMIT $4
        "#,
    )
    .bind(project_id)
    .bind(&cleaned_query)
    .bind(Vector::from(embedding.to_vec()))
    .bind(limit)
    .bind(metadata_filter)
    .bind(MAX_COSINE_DISTANCE)
    .fetch_all(pool)
    .await?;

    rows.into_iter().map(memory_from_row).collect()
}

fn clean_lexical_query(query_text: &str) -> String {
    const STOPWORDS: &[&str] = &[
        "como", "cómo", "cual", "cuál", "cuales", "cuáles", "cuanto", "cuánto", "cuantos",
        "cuántos", "cuanta", "cuánta", "cuantas", "cuántas", "donde", "dónde", "quien", "quién",
        "quienes", "quiénes", "que", "qué", "cada", "para", "por", "con", "sin", "sobre", "entre",
        "hacia", "desde", "del", "las", "los", "una", "uno", "unos", "unas",
    ];
    let cleaned: Vec<&str> = query_text
        .split(|c: char| !c.is_alphanumeric() && c != '_' && c != '-')
        .filter(|word| {
            let lower = word.to_lowercase();
            !lower.is_empty() && !STOPWORDS.contains(&lower.as_str())
        })
        .collect();
    if cleaned.is_empty() {
        query_text.to_string()
    } else {
        cleaned.join(" ")
    }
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

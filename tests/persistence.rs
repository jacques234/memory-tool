use memory_tool::infrastructure::database::{search_similar, store_memory};
use serde_json::json;
use sqlx::PgPool;

static DB_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn test_pool() -> Result<PgPool, Box<dyn std::error::Error + Send + Sync>> {
    let pool = PgPool::connect(env!("TEST_DATABASE_URL")).await?;
    sqlx::migrate!("./migrations").run(&pool).await?;
    Ok(pool)
}

#[tokio::test]
async fn test_store_memory_persists_record() -> Result<(), Box<dyn std::error::Error + Send + Sync>>
{
    let _guard = DB_LOCK.lock().await;
    let pool = test_pool().await?;
    sqlx::query("TRUNCATE agent_memory").execute(&pool).await?;

    let embedding = vec![0.1_f32; 768];
    let metadata = json!({"source": "test"});
    let record = store_memory(&pool, "hello", &embedding, &metadata).await?;

    assert!(!record.id.is_nil());
    assert_eq!(record.project_id, "default");
    assert_eq!(record.content, "hello");
    assert_eq!(record.embedding, embedding);
    assert_eq!(record.metadata, metadata);

    let stored_content =
        sqlx::query_scalar::<_, String>("SELECT content FROM agent_memory WHERE id = $1")
            .bind(record.id)
            .fetch_one(&pool)
            .await?;
    assert_eq!(stored_content, "hello");
    Ok(())
}

#[tokio::test]
async fn test_search_similar_returns_nearest_first(
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let _guard = DB_LOCK.lock().await;
    let pool = test_pool().await?;
    sqlx::query("TRUNCATE agent_memory").execute(&pool).await?;

    let mut exact = vec![0.0_f32; 768];
    exact[0] = 1.0;
    let mut closer = vec![0.0_f32; 768];
    closer[0] = 0.9;
    closer[1] = 0.1;
    let mut farther = vec![0.0_f32; 768];
    farther[1] = 1.0;

    store_memory(&pool, "exact", &exact, &json!({})).await?;
    store_memory(&pool, "closer", &closer, &json!({})).await?;
    store_memory(&pool, "farther", &farther, &json!({})).await?;

    let results = search_similar(&pool, &exact, 2).await?;
    assert_eq!(results.len(), 2);
    assert_eq!(results[0].content, "exact");
    assert_eq!(results[1].content, "closer");
    Ok(())
}

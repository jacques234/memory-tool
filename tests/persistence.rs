use memory_tool::infrastructure::database::{search_hybrid, search_similar, store_memory};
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
    let record = store_memory(&pool, "default", "hello", &embedding, &metadata).await?;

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

    store_memory(&pool, "default", "exact", &exact, &json!({})).await?;
    store_memory(&pool, "default", "closer", &closer, &json!({})).await?;
    store_memory(&pool, "default", "farther", &farther, &json!({})).await?;

    let results = search_similar(&pool, "default", &exact, 2, None).await?;
    assert_eq!(results.len(), 2);
    assert_eq!(results[0].content, "exact");
    assert_eq!(results[1].content, "closer");
    Ok(())
}

#[tokio::test]
async fn test_search_filters_by_project_id() -> Result<(), Box<dyn std::error::Error + Send + Sync>>
{
    let _guard = DB_LOCK.lock().await;
    let pool = test_pool().await?;
    sqlx::query("TRUNCATE agent_memory").execute(&pool).await?;

    let mut closest = vec![0.0_f32; 768];
    closest[0] = 1.0;
    let mut farther = vec![0.0_f32; 768];
    farther[1] = 1.0;

    store_memory(&pool, "proyecto-B", "closest-B", &closest, &json!({})).await?;
    store_memory(&pool, "proyecto-A", "farther-A", &farther, &json!({})).await?;

    let results = search_similar(&pool, "proyecto-A", &closest, 10, None).await?;
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].content, "farther-A");
    assert_eq!(results[0].project_id, "proyecto-A");
    Ok(())
}

#[tokio::test]
async fn test_search_filters_by_metadata() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let _guard = DB_LOCK.lock().await;
    let pool = test_pool().await?;
    sqlx::query("TRUNCATE agent_memory").execute(&pool).await?;

    let embedding = vec![0.1_f32; 768];
    store_memory(
        &pool,
        "proyecto-A",
        "matching",
        &embedding,
        &json!({"source": "notes", "lang": "es"}),
    )
    .await?;
    store_memory(
        &pool,
        "proyecto-A",
        "nonmatching",
        &embedding,
        &json!({"source": "documents"}),
    )
    .await?;
    store_memory(
        &pool,
        "proyecto-B",
        "other-project",
        &embedding,
        &json!({"source": "notes"}),
    )
    .await?;

    let results = search_similar(
        &pool,
        "proyecto-A",
        &embedding,
        10,
        Some(&json!({"source": "notes"})),
    )
    .await?;
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].content, "matching");
    Ok(())
}

#[tokio::test]
async fn test_search_hybrid_excludes_distant_unrelated_records(
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let _guard = DB_LOCK.lock().await;
    let pool = test_pool().await?;
    sqlx::query("TRUNCATE agent_memory").execute(&pool).await?;

    let mut db_embedding = vec![0.0_f32; 768];
    db_embedding[0] = 1.0;
    let mut dog_query_embedding = vec![0.0_f32; 768];
    dog_query_embedding[1] = 1.0;

    store_memory(
        &pool,
        "mi-proyecto",
        "La base de datos de producción corre en el puerto 5432 y usa PostgreSQL 17.",
        &db_embedding,
        &json!({"categoria": "infraestructura"}),
    )
    .await?;

    let results = search_hybrid(
        &pool,
        "mi-proyecto",
        "¿perro?",
        &dog_query_embedding,
        5,
        None,
    )
    .await?;
    assert!(
        results.is_empty(),
        "expected no results for unrelated query, got: {results:?}"
    );
    Ok(())
}

#[tokio::test]
async fn test_search_hybrid_boosts_and_rescues_keyword_matches(
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let _guard = DB_LOCK.lock().await;
    let pool = test_pool().await?;
    sqlx::query("TRUNCATE agent_memory").execute(&pool).await?;

    let mut query_embedding = vec![0.0_f32; 768];
    query_embedding[0] = 1.0;

    let mut dual_embedding = vec![0.0_f32; 768];
    dual_embedding[0] = 0.8;
    dual_embedding[1] = 0.6;

    let mut distant_embedding = vec![0.0_f32; 768];
    distant_embedding[2] = 1.0;

    store_memory(
        &pool,
        "proyecto-A",
        "El servidor principal procesa solicitudes web.",
        &query_embedding,
        &json!({"source": "notes"}),
    )
    .await?;
    store_memory(
        &pool,
        "proyecto-A",
        "La base de datos usa PostgreSQL en el puerto 5432.",
        &dual_embedding,
        &json!({"source": "notes"}),
    )
    .await?;
    store_memory(
        &pool,
        "proyecto-A",
        "Regla de firewall: abrir puerto 5432 TCP.",
        &distant_embedding,
        &json!({"source": "notes"}),
    )
    .await?;
    store_memory(
        &pool,
        "proyecto-B",
        "puerto 5432 en otro proyecto",
        &query_embedding,
        &json!({"source": "notes"}),
    )
    .await?;

    let results = search_hybrid(
        &pool,
        "proyecto-A",
        "¿qué puerto 5432 usamos?",
        &query_embedding,
        10,
        Some(&json!({"source": "notes"})),
    )
    .await?;

    assert_eq!(results.len(), 3);
    assert_eq!(
        results[0].content,
        "La base de datos usa PostgreSQL en el puerto 5432."
    );
    assert!(results
        .iter()
        .any(|r| r.content == "Regla de firewall: abrir puerto 5432 TCP."));
    assert!(results.iter().all(|r| r.project_id == "proyecto-A"));
    Ok(())
}

use memory_tool::{
    domain::models::MemoryRecord,
    infrastructure::{database::store_memory, ollama_client::OllamaClient},
    router, AppState,
};
use serde_json::json;
use sqlx::PgPool;
use std::{
    io::{Read, Write},
    net::TcpListener,
    thread,
};
use tokio::task::JoinHandle;

static HTTP_DB_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

type TestError = Box<dyn std::error::Error + Send + Sync>;

async fn http_pool() -> Result<PgPool, TestError> {
    let pool = PgPool::connect(env!("TEST_HTTP_DATABASE_URL")).await?;
    sqlx::migrate!("./migrations").run(&pool).await?;
    Ok(pool)
}

fn mock_ollama() -> Result<(String, thread::JoinHandle<Result<(), std::io::Error>>), std::io::Error>
{
    mock_ollama_n(1)
}

fn mock_ollama_n(
    expected_requests: usize,
) -> Result<(String, thread::JoinHandle<Result<(), std::io::Error>>), std::io::Error> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let address = listener.local_addr()?;
    let response_body = json!({
        "model": "nomic-embed-text",
        "embeddings": [vec![0.1_f32; 768]]
    })
    .to_string();
    let server = thread::spawn(move || -> Result<(), std::io::Error> {
        for _ in 0..expected_requests {
            let (mut stream, _) = listener.accept()?;
            let mut buffer = [0_u8; 4096];
            let _ = stream.read(&mut buffer)?;
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                response_body.len(),
                response_body
            );
            stream.write_all(response.as_bytes())?;
        }
        Ok(())
    });
    Ok((format!("http://{address}"), server))
}

async fn spawn_app(pool: PgPool, ollama_url: &str) -> Result<(String, JoinHandle<()>), TestError> {
    let state = AppState::new(pool, OllamaClient::new(ollama_url)?);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, router(state)).await;
    });
    Ok((format!("http://{address}"), server))
}

#[tokio::test]
async fn test_store_memory_endpoint() -> Result<(), TestError> {
    let _guard = HTTP_DB_LOCK.lock().await;
    let pool = http_pool().await?;
    sqlx::query("TRUNCATE agent_memory").execute(&pool).await?;
    let (ollama_url, ollama_server) = mock_ollama()?;
    let (base_url, app_server) = spawn_app(pool.clone(), &ollama_url).await?;

    let response = reqwest::Client::new()
        .post(format!("{base_url}/memory/store"))
        .json(&json!({
            "project_id": "proyecto-A",
            "content": "hello",
            "metadata": {"source": "notes"}
        }))
        .send()
        .await?;
    assert_eq!(response.status(), 201);
    let record = response.json::<MemoryRecord>().await?;
    assert_eq!(record.project_id, "proyecto-A");
    assert_eq!(record.content, "hello");
    assert_eq!(record.embedding.len(), 768);
    assert_eq!(record.metadata, json!({"source": "notes"}));

    let stored_content =
        sqlx::query_scalar::<_, String>("SELECT content FROM agent_memory WHERE id = $1")
            .bind(record.id)
            .fetch_one(&pool)
            .await?;
    assert_eq!(stored_content, "hello");

    app_server.abort();
    ollama_server
        .join()
        .map_err(|_| std::io::Error::other("mock Ollama panicked"))??;
    Ok(())
}

#[tokio::test]
async fn test_search_memory_endpoint() -> Result<(), TestError> {
    let _guard = HTTP_DB_LOCK.lock().await;
    let pool = http_pool().await?;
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

    let (ollama_url, ollama_server) = mock_ollama()?;
    let (base_url, app_server) = spawn_app(pool, &ollama_url).await?;
    let response = reqwest::Client::new()
        .post(format!("{base_url}/memory/search"))
        .json(&json!({
            "project_id": "proyecto-A",
            "query": "hello",
            "limit": 10,
            "metadata": {"source": "notes"}
        }))
        .send()
        .await?;
    assert_eq!(response.status(), 200);
    let records = response.json::<Vec<MemoryRecord>>().await?;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].content, "matching");
    assert_eq!(records[0].embedding.len(), 768);

    app_server.abort();
    ollama_server
        .join()
        .map_err(|_| std::io::Error::other("mock Ollama panicked"))??;
    Ok(())
}

#[tokio::test]
async fn test_empty_project_id_returns_bad_request() -> Result<(), TestError> {
    let _guard = HTTP_DB_LOCK.lock().await;
    let pool = http_pool().await?;
    sqlx::query("TRUNCATE agent_memory").execute(&pool).await?;
    let (base_url, app_server) = spawn_app(pool.clone(), "http://127.0.0.1:9").await?;
    let client = reqwest::Client::new();

    let store_response = client
        .post(format!("{base_url}/memory/store"))
        .json(&json!({"project_id": " ", "content": "hello"}))
        .send()
        .await?;
    assert_eq!(store_response.status(), 400);

    let search_response = client
        .post(format!("{base_url}/memory/search"))
        .json(&json!({"project_id": "", "query": "hello"}))
        .send()
        .await?;
    assert_eq!(search_response.status(), 400);

    let count = sqlx::query_scalar::<_, i64>("SELECT count(*) FROM agent_memory")
        .fetch_one(&pool)
        .await?;
    assert_eq!(count, 0);
    app_server.abort();
    Ok(())
}

#[tokio::test]
async fn test_search_memory_endpoint_excludes_unrelated_and_rescues_keywords(
) -> Result<(), TestError> {
    let _guard = HTTP_DB_LOCK.lock().await;
    let pool = http_pool().await?;
    sqlx::query("TRUNCATE agent_memory").execute(&pool).await?;

    // Orthogonal to mock_ollama's vec![0.1; 768]: dot product is 0.1 - 0.1 = 0.0 -> cosine distance 1.0 > 0.48
    let mut orthogonal = vec![0.0_f32; 768];
    orthogonal[0] = 1.0;
    orthogonal[1] = -1.0;

    store_memory(
        &pool,
        "mi-proyecto",
        "La base de datos de producción corre en el puerto 5432 y usa PostgreSQL 17.",
        &orthogonal,
        &json!({"categoria": "infraestructura"}),
    )
    .await?;

    let (ollama_url, ollama_server) = mock_ollama()?;
    let (base_url, app_server) = spawn_app(pool.clone(), &ollama_url).await?;
    let client = reqwest::Client::new();

    let unrelated = client
        .post(format!("{base_url}/memory/search"))
        .json(&json!({
            "project_id": "mi-proyecto",
            "query": "¿perro?",
            "limit": 5
        }))
        .send()
        .await?;
    assert_eq!(unrelated.status(), 200);
    let unrelated_records = unrelated.json::<Vec<MemoryRecord>>().await?;
    assert!(unrelated_records.is_empty());

    ollama_server
        .join()
        .map_err(|_| std::io::Error::other("mock Ollama panicked"))??;
    app_server.abort();

    let (ollama_url_2, ollama_server_2) = mock_ollama()?;
    let (base_url_2, app_server_2) = spawn_app(pool, &ollama_url_2).await?;

    let lexical = client
        .post(format!("{base_url_2}/memory/search"))
        .json(&json!({
            "project_id": "mi-proyecto",
            "query": "PostgreSQL 17",
            "limit": 5
        }))
        .send()
        .await?;
    assert_eq!(lexical.status(), 200);
    let lexical_records = lexical.json::<Vec<MemoryRecord>>().await?;
    assert_eq!(lexical_records.len(), 1);
    assert!(lexical_records[0].content.contains("PostgreSQL 17"));

    app_server_2.abort();
    ollama_server_2
        .join()
        .map_err(|_| std::io::Error::other("mock Ollama panicked"))??;
    Ok(())
}

#[tokio::test]
async fn test_store_multi_paragraph_summary_creates_children_and_search_returns_only_parent(
) -> Result<(), TestError> {
    let _guard = HTTP_DB_LOCK.lock().await;
    let pool = http_pool().await?;
    sqlx::query("TRUNCATE agent_memory").execute(&pool).await?;

    // 1 parent embedding + 2 child paragraph embeddings + 1 search embedding = 4 Ollama calls
    let (ollama_url, ollama_server) = mock_ollama_n(4)?;
    let (base_url, app_server) = spawn_app(pool.clone(), &ollama_url).await?;
    let client = reqwest::Client::new();

    let summary = "Resumen de la sesión de arquitectura con el equipo técnico de backend y devops para definir estándares.\n\nDecisión tomada: El servicio de autenticación usará tokens JWT con rotación cada 15 minutos en producción.";

    let store_resp = client
        .post(format!("{base_url}/memory/store"))
        .json(&json!({
            "project_id": "proyecto-A",
            "content": summary,
            "metadata": {"kind": "summary"}
        }))
        .send()
        .await?;
    assert_eq!(store_resp.status(), 201);
    let stored_parent = store_resp.json::<MemoryRecord>().await?;
    assert_eq!(stored_parent.content, summary);

    let total_rows = sqlx::query_scalar::<_, i64>("SELECT count(*) FROM agent_memory")
        .fetch_one(&pool)
        .await?;
    let child_rows =
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM agent_memory WHERE parent_id = $1")
            .bind(stored_parent.id)
            .fetch_one(&pool)
            .await?;
    assert_eq!(total_rows, 3, "expected 1 parent + 2 child rows");
    assert_eq!(child_rows, 2, "expected 2 child rows linked to parent");

    let search_resp = client
        .post(format!("{base_url}/memory/search"))
        .json(&json!({
            "project_id": "proyecto-A",
            "query": "rotación de tokens JWT",
            "limit": 10
        }))
        .send()
        .await?;
    assert_eq!(search_resp.status(), 200);
    let results = search_resp.json::<Vec<MemoryRecord>>().await?;
    assert_eq!(
        results.len(),
        1,
        "search must return only the deduplicated parent"
    );
    assert_eq!(results[0].id, stored_parent.id);
    assert_eq!(results[0].content, summary);

    app_server.abort();
    ollama_server
        .join()
        .map_err(|_| std::io::Error::other("mock Ollama panicked"))??;
    Ok(())
}

#[tokio::test]
async fn test_search_memory_reranks_and_filters_discarded_decisions_outside_db(
) -> Result<(), TestError> {
    let _guard = HTTP_DB_LOCK.lock().await;
    let pool = http_pool().await?;
    sqlx::query("TRUNCATE agent_memory").execute(&pool).await?;

    let discarded_embedding = vec![0.1_f32; 768];
    let mut active_embedding = vec![0.1_f32; 768];
    active_embedding[0] = 0.2_f32;

    let discarded = store_memory(
        &pool,
        "proyecto-A",
        "Descartamos configurar el TTL de Redis en caché; no usaremos Redis.",
        &discarded_embedding,
        &json!({"status": "discarded"}),
    )
    .await?;
    let active = store_memory(
        &pool,
        "proyecto-A",
        "Decisión final: Las sesiones activas se guardarán en Redis con un TTL de 120 segundos.",
        &active_embedding,
        &json!({"status": "accepted"}),
    )
    .await?;

    // Make `discarded` slightly newer in PostgreSQL so DB RRF + recency ranks `discarded` at index 0 and `active` at index 1
    sqlx::query("UPDATE agent_memory SET created_at = NOW() - INTERVAL '2 days' WHERE id = $1")
        .bind(active.id)
        .execute(&pool)
        .await?;

    let listener = TcpListener::bind("127.0.0.1:0")?;
    let address = listener.local_addr()?;
    let embed_body = json!({
        "model": "nomic-embed-text",
        "embeddings": [vec![0.1_f32; 768]]
    })
    .to_string();
    // Cross-Encoder scores: index 0 (discarded) gets 1.0 (< 3.0 threshold -> filtered out!), index 1 (active) gets 9.5
    let rerank_body = json!({
        "model": "qwen2.5:0.5b",
        "response": "{\"scores\":[{\"index\":0,\"score\":1.0},{\"index\":1,\"score\":9.5}]}"
    })
    .to_string();

    let ollama_server = thread::spawn(move || -> Result<(), std::io::Error> {
        for body in [embed_body, rerank_body] {
            let (mut stream, _) = listener.accept()?;
            let mut buffer = [0_u8; 8192];
            let _ = stream.read(&mut buffer)?;
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            stream.write_all(response.as_bytes())?;
        }
        Ok(())
    });

    let (base_url, app_server) = spawn_app(pool, &format!("http://{address}")).await?;
    let response = reqwest::Client::new()
        .post(format!("{base_url}/memory/search"))
        .json(&json!({
            "project_id": "proyecto-A",
            "query": "¿cuánto dura el TTL de Redis?",
            "limit": 5
        }))
        .send()
        .await?;
    assert_eq!(response.status(), 200);
    let results = response.json::<Vec<MemoryRecord>>().await?;

    assert_eq!(
        results.len(),
        1,
        "Cross-Encoder must filter out the discarded decision (score < 3.0) and keep only the active decision"
    );
    assert_eq!(results[0].id, active.id);
    assert_eq!(results[0].id != discarded.id, true);

    app_server.abort();
    ollama_server
        .join()
        .map_err(|_| std::io::Error::other("mock Ollama panicked"))??;
    Ok(())
}

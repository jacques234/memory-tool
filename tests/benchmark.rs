//! Benchmark de calidad con modelos reales: corpus adversarial y 8 escenarios
//! portados de `scripts/benchmark_rag.ps1`. Usa los modelos ya descargados en
//! la carpeta de datos (`MEMORY_TOOL_HOME` o `~/.memory-tool`) y nunca
//! descarga; la base de datos va en un tempdir. Usa `SearchConfig::default()`
//! y el re-ranker, igual que el binario.
//!
//! `cargo test --release --test benchmark -- --ignored --nocapture`

use std::path::PathBuf;
use std::sync::OnceLock;

use chrono::{Duration, Utc};
use memory_tool::domain::error::MemoryError;
use memory_tool::domain::models::SearchHit;
use memory_tool::domain::models::{Kind, Memory};
use memory_tool::domain::ports::{Embedder, Reranker};
use memory_tool::infrastructure::models::{
    models_present, FastEmbedder, FastReranker, EMBEDDING_DIMENSION, EMBEDDING_MODEL_ID,
};
use memory_tool::infrastructure::paths::{data_dir, models_dir};
use memory_tool::infrastructure::store::Store;
use memory_tool::services::memory_service::{MemoryService, NewMemory, SearchFilter, StoreOutcome};
use memory_tool::services::ranking::SearchConfig;
use serde_json::{json, Value};

type TestError = Box<dyn std::error::Error>;

const PROJECT: &str = "benchmark-rag";
const INTRUDER: &str = "proyecto-intruso";

const DOC1: &str = "Decisión de arquitectura de mensajería: La cola de pagos en producción corre exclusivamente sobre AWS SQS FIFO con reintentos exponenciales y DLQ.";
const DOC2: &str = "Propuesta descartada de cola de pagos: Evaluamos usar Kafka y RabbitMQ para la cola de pagos en producción, pero descartamos usar Kafka y RabbitMQ por alto costo operativo. No se usarán.";
const DOC3_PARAGRAPHS: [&str; 5] = [
    "Reporte Post-Mortem del incidente de pasarela de cobros ocurrido durante el cierre mensual de facturación en los servidores principales.",
    "Durante la primera hora se revisaron las conexiones del balanceador de carga y los certificados TLS internos sin encontrar anomalías de red.",
    "Los paneles de monitoreo de Stripe mostraban reintentos acumulados desde tres regiones distintas hacia el endpoint de notificaciones asíncronas.",
    "Acción correctiva aplicada: El límite de rate-limit del webhook de Stripe quedó fijado estrictamente en 85 peticiones por segundo por dirección IP en el gateway.",
    "Finalmente se verificó que los eventos pendientes drenaran sin pérdida de transacciones y se actualizó el runbook de guardia del equipo.",
];
const DOC4: &str = "Incidente de base de datos: Se detectó el código de fallo ERR_PG_LOCK_9042 al ejecutar una migración concurrente sobre la tabla de facturas.";
const DOC5: &str = "Configuración temporal de staging: El límite de rate-limit del webhook de Stripe en pruebas es de 9999 peticiones por segundo.";
const DOC6: &str = "En este otro proyecto la cola de pagos usa Azure Service Bus y el webhook de Stripe tiene límite de 5000 peticiones por segundo.";
const DOC7: &str = "Política de backups de base de datos: Los respaldos automáticos de PostgreSQL se ejecutan cada 24 horas hacia un bucket S3 estándar.";
const DOC8: &str = "Política de backups de base de datos: Los respaldos automáticos de PostgreSQL se ejecutan cada 6 horas hacia un bucket S3 con replicación cruzada.";

const QUEUE_QUERY: &str = "¿Qué tecnología usamos para la cola de pagos en producción?";

/// Models folder inside the data folder; fails clearly if models are missing.
fn bench_models_dir() -> Result<PathBuf, TestError> {
    let dir = models_dir(&data_dir()?);
    if !models_present(&dir) {
        return Err(format!(
            "los modelos no están en {}: define MEMORY_TOOL_HOME con una carpeta que \
             tenga los modelos descargados (o ejecuta \"memory-tool doctor --download\")",
            dir.display()
        )
        .into());
    }
    Ok(dir)
}

fn shared_embedder() -> Result<&'static FastEmbedder, TestError> {
    static EMBEDDER: OnceLock<FastEmbedder> = OnceLock::new();
    let dir = bench_models_dir()?;
    Ok(EMBEDDER.get_or_init(|| FastEmbedder::new(dir, false)))
}

fn shared_reranker() -> Result<&'static FastReranker, TestError> {
    static RERANKER: OnceLock<FastReranker> = OnceLock::new();
    let dir = bench_models_dir()?;
    Ok(RERANKER.get_or_init(|| FastReranker::new(dir, false)))
}

/// Delegates to the process-wide embedder so every scenario loads it once.
struct SharedEmbedder(&'static FastEmbedder);

impl Embedder for SharedEmbedder {
    fn model_id(&self) -> &str {
        self.0.model_id()
    }
    fn dimension(&self) -> usize {
        self.0.dimension()
    }
    fn embed_passages(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, MemoryError> {
        self.0.embed_passages(texts)
    }
    fn embed_query(&self, text: &str) -> Result<Vec<f32>, MemoryError> {
        self.0.embed_query(text)
    }
}

struct SharedReranker(&'static FastReranker);

impl Reranker for SharedReranker {
    fn rerank(&self, query: &str, documents: &[String]) -> Result<Vec<f32>, MemoryError> {
        self.0.rerank(query, documents)
    }
}

/// The binary always re-ranks. `MEMORY_TOOL_BENCH_NO_RERANKER=1` measures the
/// RRF-only path (it fails scenarios 7 and 8: off-topic queries still match
/// common words lexically and e5 cosines of unrelated text reach ~0.83).
fn use_reranker() -> bool {
    !std::env::var("MEMORY_TOOL_BENCH_NO_RERANKER").is_ok_and(|v| v == "1")
}

/// Stores the corpus document unconditionally (no duplicate check).
fn put(
    service: &mut MemoryService,
    project: &str,
    content: &str,
    metadata: Option<Value>,
) -> Result<Memory, TestError> {
    put_flagged(service, project, content, metadata, false)
}

fn put_flagged(
    service: &mut MemoryService,
    project: &str,
    content: &str,
    metadata: Option<Value>,
    rejected: bool,
) -> Result<Memory, TestError> {
    let outcome = service.store(NewMemory {
        project_id: project,
        content,
        kind: Kind::Project,
        metadata,
        force: true,
        supersedes: None,
        rejected,
    })?;
    match outcome {
        StoreOutcome::Stored(memory) => Ok(memory),
        StoreOutcome::Duplicate(_) => Err("duplicado inesperado con force".into()),
    }
}

struct Bench {
    _dir: tempfile::TempDir,
    service: MemoryService,
    postmortem_id: String,
}

/// Fresh database with the whole corpus (doc7 stored 90 days ago).
fn bench() -> Result<Bench, TestError> {
    let dir = tempfile::tempdir()?;
    let store = Store::open(
        &dir.path().join("memory.db"),
        EMBEDDING_MODEL_ID,
        EMBEDDING_DIMENSION,
    )?;
    let reranker: Option<Box<dyn Reranker>> = if use_reranker() {
        Some(Box::new(SharedReranker(shared_reranker()?)))
    } else {
        None
    };
    let mut service = MemoryService::new(
        store,
        Box::new(SharedEmbedder(shared_embedder()?)),
        reranker,
        SearchConfig::default(),
    );
    let prod_messaging =
        |status: &str| json!({"env": "prod", "topic": "messaging", "status": status});
    put(
        &mut service,
        PROJECT,
        DOC1,
        Some(prod_messaging("accepted")),
    )?;
    // The agent flags a turned-down proposal when it stores it.
    put_flagged(
        &mut service,
        PROJECT,
        DOC2,
        Some(prod_messaging("discarded")),
        true,
    )?;
    let postmortem = put(
        &mut service,
        PROJECT,
        &DOC3_PARAGRAPHS.join("\n\n"),
        Some(json!({"env": "prod", "kind": "postmortem"})),
    )?;
    put(
        &mut service,
        PROJECT,
        DOC4,
        Some(json!({"env": "prod", "kind": "incident"})),
    )?;
    put(
        &mut service,
        PROJECT,
        DOC5,
        Some(json!({"env": "staging", "kind": "config"})),
    )?;
    put(&mut service, INTRUDER, DOC6, Some(json!({"env": "prod"})))?;
    let backups = json!({"env": "prod", "topic": "backups"});
    service.store_at(
        NewMemory {
            project_id: PROJECT,
            content: DOC7,
            kind: Kind::Project,
            metadata: Some(backups.clone()),
            force: true,
            supersedes: None,
            rejected: false,
        },
        Utc::now() - Duration::days(90),
    )?;
    put(&mut service, PROJECT, DOC8, Some(backups))?;
    Ok(Bench {
        _dir: dir,
        service,
        postmortem_id: postmortem.id,
    })
}

/// Runs the query and prints every hit with its score (stderr) for calibration.
fn search(
    bench: &Bench,
    scenario: &str,
    query: &str,
    limit: usize,
    metadata: Option<Value>,
) -> Result<Vec<SearchHit>, TestError> {
    let hits = bench.service.search(
        PROJECT,
        query,
        limit,
        &SearchFilter {
            metadata,
            kind: None,
            ..Default::default()
        },
    )?;
    let mode = if use_reranker() {
        "re-ranker"
    } else {
        "sin re-ranker"
    };
    eprintln!(
        "[{scenario}] ({mode}) {query:?} -> {} resultado(s)",
        hits.len()
    );
    for hit in &hits {
        let preview: String = hit.memory.content.chars().take(90).collect();
        eprintln!("    {:.6}  {preview}", hit.score);
    }
    Ok(hits)
}

#[test]
#[ignore]
fn s1_negation_trap_top1() -> Result<(), TestError> {
    let b = bench()?;
    let hits = search(&b, "1", QUEUE_QUERY, 1, None)?;
    assert!(!hits.is_empty(), "sin resultados");
    assert!(hits[0].memory.content.contains("AWS SQS FIFO"));
    Ok(())
}

#[test]
#[ignore]
fn s2_rejected_decision_is_labelled_and_last() -> Result<(), TestError> {
    let b = bench()?;
    let hits = search(&b, "2", QUEUE_QUERY, 5, None)?;
    assert!(!hits.is_empty(), "sin resultados");
    assert!(hits[0].memory.content.contains("AWS SQS FIFO"));
    let first_rejected = hits.iter().position(|h| h.memory.rejected);
    if let Some(first) = first_rejected {
        assert!(hits[first..].iter().all(|h| h.memory.rejected));
    }
    assert!(hits
        .iter()
        .filter(|h| h.memory.content.contains("descartamos usar Kafka"))
        .all(|h| h.memory.rejected));
    Ok(())
}

#[test]
#[ignore]
fn s3_needle_in_haystack_parent_once() -> Result<(), TestError> {
    let b = bench()?;
    let hits = search(
        &b,
        "3",
        "¿Cuál es el límite de peticiones por segundo del webhook de Stripe?",
        3,
        Some(json!({"env": "prod"})),
    )?;
    assert!(!hits.is_empty(), "sin resultados");
    assert!(hits[0].memory.content.contains("85 peticiones por segundo"));
    assert!(hits[0].memory.content.contains("Reporte Post-Mortem"));
    let parents = hits
        .iter()
        .filter(|h| h.memory.id == b.postmortem_id)
        .count();
    assert_eq!(parents, 1);
    Ok(())
}

#[test]
#[ignore]
fn s4_lexical_rescue_exact_code() -> Result<(), TestError> {
    let b = bench()?;
    let hits = search(&b, "4", "ERR_PG_LOCK_9042", 1, None)?;
    assert_eq!(hits.len(), 1);
    assert!(hits[0].memory.content.contains("ERR_PG_LOCK_9042"));
    Ok(())
}

#[test]
#[ignore]
fn s5_project_and_metadata_isolation() -> Result<(), TestError> {
    let b = bench()?;
    let hits = search(
        &b,
        "5",
        "webhook de Stripe peticiones por segundo",
        5,
        Some(json!({"env": "prod"})),
    )?;
    assert!(!hits.is_empty(), "sin resultados");
    for hit in &hits {
        assert!(!hit.memory.content.contains("9999"));
        assert!(!hit.memory.content.contains("5000"));
        assert_eq!(hit.memory.project_id, PROJECT);
    }
    Ok(())
}

#[test]
#[ignore]
fn s6_recency_decay() -> Result<(), TestError> {
    let b = bench()?;
    let hits = search(
        &b,
        "6",
        "¿Cada cuántas horas se ejecutan los respaldos automáticos de PostgreSQL hacia S3?",
        2,
        None,
    )?;
    assert!(!hits.is_empty(), "sin resultados");
    assert!(hits[0].memory.content.contains("cada 6 horas"));
    Ok(())
}

#[test]
#[ignore]
fn s7_out_of_domain_general_noise() -> Result<(), TestError> {
    let b = bench()?;
    let hits = search(
        &b,
        "7",
        "¿Cómo se prepara una lasaña boloñesa tradicional al horno?",
        5,
        None,
    )?;
    assert!(hits.is_empty(), "{} resultado(s)", hits.len());
    Ok(())
}

#[test]
#[ignore]
fn s8_out_of_domain_technical_noise() -> Result<(), TestError> {
    let b = bench()?;
    let hits = search(
        &b,
        "8",
        "¿Cómo compilar un kernel de Linux para Raspberry Pi en arquitectura ARM64?",
        5,
        None,
    )?;
    assert!(hits.is_empty(), "{} resultado(s)", hits.len());
    Ok(())
}

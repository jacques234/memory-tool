//! Calibración del umbral de duplicados con modelos reales (e5-small int8).
//! Cada par usa una base nueva; la similitud se imprime a stderr.
//!
//! `MEMORY_TOOL_HOME="$TEMP/mt-manual" cargo test --release --test duplicates -- --ignored --nocapture`

use std::path::PathBuf;
use std::sync::OnceLock;

use memory_tool::domain::error::MemoryError;
use memory_tool::domain::models::Kind;
use memory_tool::domain::ports::Embedder;
use memory_tool::infrastructure::models::{
    models_present, FastEmbedder, EMBEDDING_DIMENSION, EMBEDDING_MODEL_ID,
};
use memory_tool::infrastructure::paths::{data_dir, models_dir};
use memory_tool::infrastructure::store::Store;
use memory_tool::services::memory_service::{MemoryService, NewMemory, StoreOutcome};
use memory_tool::services::ranking::SearchConfig;

type TestError = Box<dyn std::error::Error>;

const PROJECT: &str = "duplicates";

fn dup_models_dir() -> Result<PathBuf, TestError> {
    let dir = models_dir(&data_dir()?);
    if !models_present(&dir) {
        return Err(format!(
            "los modelos no están en {}: define MEMORY_TOOL_HOME con una carpeta que \
             tenga los modelos descargados",
            dir.display()
        )
        .into());
    }
    Ok(dir)
}

fn shared_embedder() -> Result<&'static FastEmbedder, TestError> {
    static EMBEDDER: OnceLock<FastEmbedder> = OnceLock::new();
    let dir = dup_models_dir()?;
    Ok(EMBEDDER.get_or_init(|| FastEmbedder::new(dir, false)))
}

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

/// Stores `first` (forced) and then `second`; returns the duplicate similarity
/// if the second was flagged, or None if it was stored.
fn second_similarity(first: &str, second: &str) -> Result<Option<f32>, TestError> {
    let dir = tempfile::tempdir()?;
    let store = Store::open(
        &dir.path().join("memory.db"),
        EMBEDDING_MODEL_ID,
        EMBEDDING_DIMENSION,
    )?;
    let mut service = MemoryService::new(
        store,
        Box::new(SharedEmbedder(shared_embedder()?)),
        None,
        SearchConfig::default(),
    );
    service.store(NewMemory {
        project_id: PROJECT,
        content: first,
        kind: Kind::Project,
        metadata: None,
        force: true,
        supersedes: None,
        rejected: false,
    })?;
    // Measure the real similarity: force the second one too only when it was
    // not flagged, so the value is printed either way via the outcome.
    let outcome = service.store(NewMemory {
        project_id: PROJECT,
        content: second,
        kind: Kind::Project,
        metadata: None,
        force: false,
        supersedes: None,
        rejected: false,
    })?;
    Ok(match outcome {
        StoreOutcome::Duplicate(d) => {
            eprintln!("DUPLICATE sim={:.4} | {first} -> {second}", d.similarity);
            Some(d.similarity)
        }
        StoreOutcome::Stored(_) => {
            eprintln!("STORED (sim < threshold) | {first} -> {second}");
            None
        }
    })
}

/// Raw similarity (max dot product) regardless of threshold, for calibration.
fn raw_similarity(first: &str, second: &str) -> Result<f32, TestError> {
    let embedder = shared_embedder()?;
    let v = embedder.embed_passages(&[first.to_string(), second.to_string()])?;
    let dot: f32 = v[0].iter().zip(&v[1]).map(|(a, b)| a * b).sum();
    eprintln!("RAW sim={dot:.4} | {first} -> {second}");
    Ok(dot)
}

fn assert_duplicate(first: &str, second: &str) -> Result<(), TestError> {
    raw_similarity(first, second)?;
    assert!(second_similarity(first, second)?.is_some());
    Ok(())
}

fn assert_stored(first: &str, second: &str) -> Result<(), TestError> {
    raw_similarity(first, second)?;
    assert!(second_similarity(first, second)?.is_none());
    Ok(())
}

#[test]
#[ignore = "requiere modelos descargados"]
fn version_bump_is_duplicate() -> Result<(), TestError> {
    assert_duplicate(
        "Usamos PostgreSQL 15 como base de datos principal.",
        "Usamos PostgreSQL 16 como base de datos principal.",
    )
}

#[test]
#[ignore = "requiere modelos descargados"]
fn paraphrased_command_is_duplicate() -> Result<(), TestError> {
    assert_duplicate(
        "Para correr los tests usa cargo test --release.",
        "Los tests se corren con cargo test --release.",
    )
}

#[test]
#[ignore = "requiere modelos descargados"]
fn reworded_limit_is_duplicate() -> Result<(), TestError> {
    assert_duplicate(
        "El webhook de Stripe admite 85 peticiones por segundo.",
        "El límite del webhook de Stripe es de 85 peticiones por segundo.",
    )
}

#[test]
#[ignore = "requiere modelos descargados"]
fn different_database_topic_is_stored() -> Result<(), TestError> {
    assert_stored(
        "Usamos PostgreSQL 15 como base de datos principal.",
        "Usamos Redis como caché de sesiones.",
    )
}

#[test]
#[ignore = "requiere modelos descargados"]
fn different_queue_decision_is_stored() -> Result<(), TestError> {
    assert_stored(
        "Decidimos usar SQS FIFO para la cola de pagos.",
        "Decidimos usar Kafka para los eventos de auditoría.",
    )
}

#[test]
#[ignore = "requiere modelos descargados"]
fn different_deploy_target_is_stored() -> Result<(), TestError> {
    assert_stored(
        "El deploy a producción se hace con GitHub Actions.",
        "El deploy a staging es manual desde la consola de AWS.",
    )
}

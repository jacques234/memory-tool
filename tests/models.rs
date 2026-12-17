//! Tests con modelos reales: descargan cientos de MB la primera vez.
//! Se ejecutan con `cargo test --test models -- --ignored`.

use std::path::PathBuf;
use std::sync::OnceLock;

use memory_tool::domain::error::MemoryError;
use memory_tool::domain::ports::{Embedder, Reranker};
use memory_tool::infrastructure::models::{
    download_models, models_present, FastEmbedder, FastReranker, EMBEDDING_DIMENSION,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

/// Carpeta compartida entre tests para descargar los modelos una sola vez.
fn shared_models_dir() -> Result<PathBuf, Box<dyn std::error::Error>> {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    let dir = DIR.get_or_init(|| std::env::temp_dir().join("memory-tool-test-models"));
    if !models_present(dir) {
        download_models(dir)?;
    }
    Ok(dir.clone())
}

fn cosine(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

#[test]
#[ignore]
fn downloads_and_reports_present() -> TestResult {
    let dir = tempfile::tempdir()?;
    assert!(!models_present(dir.path()));
    download_models(dir.path())?;
    assert!(models_present(dir.path()));
    Ok(())
}

#[test]
#[ignore]
fn embedding_has_expected_dimension_and_norm() -> TestResult {
    let embedder = FastEmbedder::new(shared_models_dir()?, false);
    let v = embedder.embed_query("hola")?;
    assert_eq!(v.len(), EMBEDDING_DIMENSION);
    assert_eq!(embedder.dimension(), 384);
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    assert!((norm - 1.0).abs() < 1e-3, "norma {norm}");
    Ok(())
}

#[test]
#[ignore]
fn paraphrase_is_closer_than_unrelated() -> TestResult {
    let embedder = FastEmbedder::new(shared_models_dir()?, false);
    let texts = vec![
        "la cola de pagos usa SQS".to_string(),
        "¿qué cola usamos para pagos?".to_string(),
        "receta de lasaña".to_string(),
    ];
    let v = embedder.embed_passages(&texts)?;
    assert_eq!(v.len(), 3);
    assert!(cosine(&v[0], &v[1]) > cosine(&v[0], &v[2]));
    Ok(())
}

#[test]
#[ignore]
fn reranker_prefers_answer() -> TestResult {
    let reranker = FastReranker::new(shared_models_dir()?, false);
    let docs = vec![
        "rate-limit del webhook de Stripe: 85 peticiones por segundo".to_string(),
        "la cola de pagos usa SQS".to_string(),
    ];
    let scores = reranker.rerank("¿límite del webhook de Stripe?", &docs)?;
    assert_eq!(scores.len(), 2);
    assert!(scores.iter().all(|s| (0.0..=1.0).contains(s)));
    assert!(scores[0] > scores[1], "{scores:?}");
    Ok(())
}

#[test]
#[ignore]
fn no_download_when_disallowed() -> TestResult {
    let dir = tempfile::tempdir()?;
    let embedder = FastEmbedder::new(dir.path().to_path_buf(), false);
    assert_eq!(embedder.embed_query("x"), Err(MemoryError::ModelsMissing));
    let reranker = FastReranker::new(dir.path().to_path_buf(), false);
    assert_eq!(
        reranker.rerank("q", &["d".to_string()]),
        Err(MemoryError::ModelsMissing)
    );
    assert_eq!(std::fs::read_dir(dir.path())?.count(), 0);
    Ok(())
}

#[test]
#[ignore]
fn rerank_without_documents_does_not_load_the_model() -> TestResult {
    let dir = tempfile::tempdir()?;
    let reranker = FastReranker::new(dir.path().to_path_buf(), false);
    assert_eq!(reranker.rerank("q", &[])?, Vec::<f32>::new());
    Ok(())
}

/// Carga ambos modelos y hace una consulta: sirve para medir el pico de RAM
/// (presupuesto de ~1 GB) desde fuera del proceso.
#[test]
#[ignore]
fn loads_both_models_for_budget_measurement() -> TestResult {
    let dir = shared_models_dir()?;
    let embedder = FastEmbedder::new(dir.clone(), false);
    let reranker = FastReranker::new(dir, false);
    let docs = vec!["la cola de pagos usa SQS".to_string(); 10];
    embedder.embed_passages(&docs)?;
    embedder.embed_query("¿qué cola usamos?")?;
    reranker.rerank("¿qué cola usamos?", &docs)?;
    Ok(())
}

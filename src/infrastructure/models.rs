//! Real models on fastembed: embedder and cross-encoder reranker, loaded lazily.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use fastembed::{
    EmbeddingModel, RerankInitOptions, RerankerModel, TextEmbedding, TextInitOptions, TextRerank,
};

use crate::domain::error::MemoryError;
use crate::domain::ports::{Embedder, Reranker};

pub const EMBEDDING_MODEL_ID: &str = "intfloat/multilingual-e5-small";
pub const EMBEDDING_DIMENSION: usize = 384;
pub const RERANKER_MODEL_ID: &str = "jinaai/jina-reranker-v2-base-multilingual";

const PASSAGE_PREFIX: &str = "passage: ";
const QUERY_PREFIX: &str = "query: ";

fn embedding_model() -> EmbeddingModel {
    EmbeddingModel::MultilingualE5Small
}

fn reranker_model() -> RerankerModel {
    RerankerModel::JINARerankerV2BaseMultilingual
}

fn model_err(e: impl std::fmt::Display) -> MemoryError {
    MemoryError::Model(e.to_string())
}

fn lock<T>(mutex: &Mutex<T>) -> Result<MutexGuard<'_, T>, MemoryError> {
    mutex
        .lock()
        .map_err(|_| MemoryError::Model("el modelo quedó en un estado inconsistente".into()))
}

/// Root of the hf-hub cache. fastembed lets `HF_HOME` override the cache dir,
/// so presence checks must resolve the same way.
fn cache_root(models_dir: &Path) -> PathBuf {
    std::env::var("HF_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| models_dir.to_path_buf())
}

/// True if some snapshot of `model_id` in the hf-hub cache holds `model_file`.
fn snapshot_has_file(models_dir: &Path, model_id: &str, model_file: &str) -> bool {
    let snapshots = cache_root(models_dir)
        .join(format!("models--{}", model_id.replace('/', "--")))
        .join("snapshots");
    std::fs::read_dir(snapshots)
        .map(|entries| {
            entries
                .flatten()
                .any(|snapshot| snapshot.path().join(model_file).exists())
        })
        .unwrap_or(false)
}

/// Whether both models are already on disk. Never downloads anything.
pub fn models_present(models_dir: &Path) -> bool {
    let embedding_file = TextEmbedding::get_model_info(&embedding_model())
        .map(|info| info.model_file.clone())
        .ok();
    let reranker_file = TextRerank::list_supported_models()
        .into_iter()
        .find(|info| info.model == reranker_model())
        .map(|info| info.model_file);
    match (embedding_file, reranker_file) {
        (Some(e), Some(r)) => {
            snapshot_has_file(models_dir, EMBEDDING_MODEL_ID, &e)
                && snapshot_has_file(models_dir, RERANKER_MODEL_ID, &r)
        }
        _ => false,
    }
}

fn load_embedder(models_dir: &Path, progress: bool) -> Result<TextEmbedding, MemoryError> {
    TextEmbedding::try_new(
        TextInitOptions::new(embedding_model())
            .with_cache_dir(models_dir.to_path_buf())
            .with_show_download_progress(progress),
    )
    .map_err(model_err)
}

fn load_reranker(models_dir: &Path, progress: bool) -> Result<TextRerank, MemoryError> {
    TextRerank::try_new(
        RerankInitOptions::new(reranker_model())
            .with_cache_dir(models_dir.to_path_buf())
            .with_show_download_progress(progress),
    )
    .map_err(model_err)
}

/// Downloads both models into `models_dir` (progress goes to stderr).
pub fn download_models(models_dir: &Path) -> Result<(), MemoryError> {
    std::fs::create_dir_all(models_dir).map_err(model_err)?;
    load_embedder(models_dir, true)?;
    load_reranker(models_dir, true)?;
    Ok(())
}

pub struct FastEmbedder {
    models_dir: PathBuf,
    allow_download: bool,
    model: Mutex<Option<TextEmbedding>>,
}

impl FastEmbedder {
    pub fn new(models_dir: PathBuf, allow_download: bool) -> Self {
        Self {
            models_dir,
            allow_download,
            model: Mutex::new(None),
        }
    }

    fn embed_prefixed(&self, prefix: &str, texts: &[String]) -> Result<Vec<Vec<f32>>, MemoryError> {
        let mut guard = lock(&self.model)?;
        if guard.is_none() {
            if !self.allow_download && !models_present(&self.models_dir) {
                return Err(MemoryError::ModelsMissing);
            }
            *guard = Some(load_embedder(&self.models_dir, self.allow_download)?);
        }
        let Some(model) = guard.as_mut() else {
            return Err(MemoryError::ModelsMissing);
        };
        let prefixed: Vec<String> = texts.iter().map(|t| format!("{prefix}{t}")).collect();
        model.embed(&prefixed, None).map_err(model_err)
    }
}

impl Embedder for FastEmbedder {
    fn model_id(&self) -> &str {
        EMBEDDING_MODEL_ID
    }

    fn dimension(&self) -> usize {
        EMBEDDING_DIMENSION
    }

    fn embed_passages(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, MemoryError> {
        if texts.is_empty() {
            return Ok(Vec::new());
        }
        self.embed_prefixed(PASSAGE_PREFIX, texts)
    }

    fn embed_query(&self, text: &str) -> Result<Vec<f32>, MemoryError> {
        self.embed_prefixed(QUERY_PREFIX, &[text.to_string()])?
            .into_iter()
            .next()
            .ok_or_else(|| MemoryError::Model("el modelo no devolvió ningún embedding".into()))
    }
}

pub struct FastReranker {
    models_dir: PathBuf,
    allow_download: bool,
    model: Mutex<Option<TextRerank>>,
}

impl FastReranker {
    pub fn new(models_dir: PathBuf, allow_download: bool) -> Self {
        Self {
            models_dir,
            allow_download,
            model: Mutex::new(None),
        }
    }
}

fn sigmoid(x: f32) -> f32 {
    1.0 / (1.0 + (-x).exp())
}

impl Reranker for FastReranker {
    fn rerank(&self, query: &str, documents: &[String]) -> Result<Vec<f32>, MemoryError> {
        if documents.is_empty() {
            return Ok(Vec::new());
        }
        let mut guard = lock(&self.model)?;
        if guard.is_none() {
            if !self.allow_download && !models_present(&self.models_dir) {
                return Err(MemoryError::ModelsMissing);
            }
            *guard = Some(load_reranker(&self.models_dir, self.allow_download)?);
        }
        let Some(model) = guard.as_mut() else {
            return Err(MemoryError::ModelsMissing);
        };
        // fastembed returns raw logits sorted by score; restore document order.
        let results = model
            .rerank(query.to_string(), documents, false, None)
            .map_err(model_err)?;
        let mut scores = vec![0.0; documents.len()];
        for r in results {
            if let Some(slot) = scores.get_mut(r.index) {
                *slot = sigmoid(r.score);
            }
        }
        Ok(scores)
    }
}

//! Real models on fastembed: embedder and cross-encoder reranker, loaded lazily.
//!
//! The embedder comes from fastembed's built-in list. The reranker is the int8
//! file of jina-reranker-v2 (the fp32 one alone is 1.1 GB), fetched with
//! hf-hub into the same cache layout and loaded as a user-defined model.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use fastembed::{
    EmbeddingModel, OnnxSource, RerankInitOptionsUserDefined, TextEmbedding, TextInitOptions,
    TextRerank, TokenizerFiles, UserDefinedRerankingModel,
};
use hf_hub::api::sync::{Api, ApiBuilder};
use hf_hub::Cache;

use crate::domain::error::MemoryError;
use crate::domain::ports::{Embedder, Reranker};

pub const EMBEDDING_MODEL_ID: &str = "intfloat/multilingual-e5-small";
pub const EMBEDDING_DIMENSION: usize = 384;
pub const RERANKER_MODEL_ID: &str = "jinaai/jina-reranker-v2-base-multilingual";
/// int8 quantization of the reranker (~280 MB).
pub const RERANKER_MODEL_FILE: &str = "onnx/model_quantized.onnx";

/// Tokenizer files every model loads, in `TokenizerFiles` field order.
const TOKENIZER_FILES: [&str; 4] = [
    "tokenizer.json",
    "config.json",
    "special_tokens_map.json",
    "tokenizer_config.json",
];

const PASSAGE_PREFIX: &str = "passage: ";
const QUERY_PREFIX: &str = "query: ";

fn embedding_model() -> EmbeddingModel {
    EmbeddingModel::MultilingualE5Small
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
/// so presence checks and reranker downloads must resolve the same way.
fn cache_root(models_dir: &Path) -> PathBuf {
    std::env::var("HF_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| models_dir.to_path_buf())
}

/// Every file fastembed loads for the embedder, or `None` if unknown.
fn embedding_files() -> Option<Vec<String>> {
    let model = embedding_model();
    let info = TextEmbedding::get_model_info(&model).ok()?;
    let mut files = vec![info.model_file.clone()];
    files.extend(info.additional_files.iter().cloned());
    files.extend(TOKENIZER_FILES.iter().map(|f| f.to_string()));
    Some(files)
}

/// Every file the reranker loads: the int8 model, then the tokenizer files.
fn reranker_files() -> Vec<&'static str> {
    let mut files = vec![RERANKER_MODEL_FILE];
    files.extend(TOKENIZER_FILES);
    files
}

/// Path of `file` in the cache entry of `model_id`, if already on disk.
fn cached_file(models_dir: &Path, model_id: &str, file: &str) -> Option<PathBuf> {
    Cache::new(cache_root(models_dir))
        .model(model_id.to_string())
        .get(file)
}

/// Whether every file both models load is already on disk. Never downloads.
pub fn models_present(models_dir: &Path) -> bool {
    let Some(embedding) = embedding_files() else {
        return false;
    };
    embedding
        .iter()
        .all(|f| cached_file(models_dir, EMBEDDING_MODEL_ID, f).is_some())
        && reranker_files()
            .iter()
            .all(|f| cached_file(models_dir, RERANKER_MODEL_ID, f).is_some())
}

/// hf-hub client on the models cache, honoring `HF_ENDPOINT` and `HF_TOKEN`
/// like fastembed does. Progress bars go to stderr.
fn hub_api(models_dir: &Path, progress: bool) -> Result<Api, MemoryError> {
    let cache = Cache::new(cache_root(models_dir));
    let endpoint = std::env::var("HF_ENDPOINT")
        .ok()
        .map(|e| e.trim_end_matches('/').to_string())
        .filter(|e| !e.is_empty())
        .unwrap_or_else(|| "https://huggingface.co".to_string());
    let token = std::env::var("HF_TOKEN")
        .ok()
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
        .or_else(|| cache.token());
    ApiBuilder::from_cache(cache)
        .with_endpoint(endpoint)
        .with_token(token)
        .with_progress(progress)
        .build()
        .map_err(model_err)
}

/// Local paths of the reranker files, in `reranker_files()` order. Downloads
/// the missing ones only when `allow_download`.
fn reranker_paths(models_dir: &Path, allow_download: bool) -> Result<Vec<PathBuf>, MemoryError> {
    if allow_download {
        let repo = hub_api(models_dir, true)?.model(RERANKER_MODEL_ID.to_string());
        reranker_files()
            .into_iter()
            .map(|f| repo.get(f).map_err(model_err))
            .collect()
    } else {
        reranker_files()
            .into_iter()
            .map(|f| {
                cached_file(models_dir, RERANKER_MODEL_ID, f).ok_or(MemoryError::ModelsMissing)
            })
            .collect()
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

fn load_reranker(models_dir: &Path, allow_download: bool) -> Result<TextRerank, MemoryError> {
    let paths = reranker_paths(models_dir, allow_download)?;
    let [model, tokenizer, config, special_tokens, tokenizer_config] = paths.as_slice() else {
        return Err(MemoryError::Model(
            "lista de archivos del re-ranker inesperada".into(),
        ));
    };
    let read = |path: &PathBuf| std::fs::read(path).map_err(model_err);
    let tokenizer_files = TokenizerFiles {
        tokenizer_file: read(tokenizer)?,
        config_file: read(config)?,
        special_tokens_map_file: read(special_tokens)?,
        tokenizer_config_file: read(tokenizer_config)?,
    };
    TextRerank::try_new_from_user_defined(
        UserDefinedRerankingModel::new(OnnxSource::File(model.clone()), tokenizer_files),
        RerankInitOptionsUserDefined::new(),
    )
    .map_err(model_err)
}

/// Downloads both models into `models_dir` (progress goes to stderr) and
/// checks that they load.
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

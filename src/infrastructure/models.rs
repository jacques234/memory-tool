//! Real models, loaded lazily through fastembed's user-defined APIs:
//! multilingual-e5-small (int8) for embeddings and jina-reranker-v2 (int8)
//! as cross-encoder. The fp32 files (470 MB + 1.1 GB) blew the ~1 GB memory
//! and download budget. Files are fetched with hf-hub into the usual cache
//! layout (`models--<org>--<name>/snapshots/<rev>`).

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use fastembed::{
    InitOptionsUserDefined, OnnxSource, Pooling, QuantizationMode, RerankInitOptionsUserDefined,
    TextEmbedding, TextRerank, TokenizerFiles, UserDefinedEmbeddingModel,
    UserDefinedRerankingModel,
};
use hf_hub::api::sync::{Api, ApiBuilder};
use hf_hub::{Cache, Repo, RepoType};

use crate::domain::error::MemoryError;
use crate::domain::ports::{Embedder, Reranker};

/// Id stored in the database: names the quantized variant so that vectors of
/// other variants are never mixed with these.
pub const EMBEDDING_MODEL_ID: &str = "Xenova/multilingual-e5-small@int8";
pub const EMBEDDING_DIMENSION: usize = 384;
/// Original repo of the embedder: tokenizer and config files.
pub const EMBEDDING_TOKENIZER_REPO: &str = "intfloat/multilingual-e5-small";
/// transformers.js conversion with a dynamic int8 export (per-channel,
/// reduce_range, ~118 MB) of the same weights.
pub const EMBEDDING_ONNX_REPO: &str = "Xenova/multilingual-e5-small";
pub const EMBEDDING_ONNX_FILE: &str = "onnx/model_quantized.onnx";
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

/// Commit each repo is fetched at. Pinned so that an upstream re-export cannot
/// change the vectors under the same database model id.
pub const EMBEDDING_TOKENIZER_REVISION: &str = "614241f622f53c4eeff9890bdc4f31cfecc418b3";
pub const EMBEDDING_ONNX_REVISION: &str = "761b726dd34fb83930e26aab4e9ac3899aa1fa78";
pub const RERANKER_REVISION: &str = "9cfeff2df7d40d1b78e75e5e9cebec92a99813c9";

/// A file of a Hugging Face model repo at a fixed revision.
#[derive(Clone, Copy)]
struct HubFile {
    repo: &'static str,
    revision: &'static str,
    file: &'static str,
}

impl HubFile {
    fn repo(self) -> Repo {
        Repo::with_revision(
            self.repo.to_string(),
            RepoType::Model,
            self.revision.to_string(),
        )
    }
}

/// A repo with the commit it is pinned to.
type PinnedRepo = (&'static str, &'static str);

/// The ONNX file of `onnx`, then the tokenizer files of `tokenizer`.
fn model_files(
    (onnx_repo, onnx_revision): PinnedRepo,
    onnx_file: &'static str,
    (tokenizer_repo, tokenizer_revision): PinnedRepo,
) -> [HubFile; 5] {
    let tokenizer = |file| HubFile {
        repo: tokenizer_repo,
        revision: tokenizer_revision,
        file,
    };
    [
        HubFile {
            repo: onnx_repo,
            revision: onnx_revision,
            file: onnx_file,
        },
        tokenizer(TOKENIZER_FILES[0]),
        tokenizer(TOKENIZER_FILES[1]),
        tokenizer(TOKENIZER_FILES[2]),
        tokenizer(TOKENIZER_FILES[3]),
    ]
}

fn embedding_files() -> [HubFile; 5] {
    model_files(
        (EMBEDDING_ONNX_REPO, EMBEDDING_ONNX_REVISION),
        EMBEDDING_ONNX_FILE,
        (EMBEDDING_TOKENIZER_REPO, EMBEDDING_TOKENIZER_REVISION),
    )
}

fn reranker_files() -> [HubFile; 5] {
    let repo = (RERANKER_MODEL_ID, RERANKER_REVISION);
    model_files(repo, RERANKER_MODEL_FILE, repo)
}

fn model_err(e: impl std::fmt::Display) -> MemoryError {
    MemoryError::Model(e.to_string())
}

fn lock<T>(mutex: &Mutex<T>) -> Result<MutexGuard<'_, T>, MemoryError> {
    mutex
        .lock()
        .map_err(|_| MemoryError::Model("el modelo quedó en un estado inconsistente".into()))
}

/// Root of the hf-hub cache: `HF_HOME` overrides the models dir, as in fastembed.
fn cache_root(models_dir: &Path) -> PathBuf {
    std::env::var("HF_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| models_dir.to_path_buf())
}

/// Path of `file` in the local cache, if already on disk. Looks straight into
/// the snapshot of the pinned commit, so it does not depend on `refs/`.
fn cached_file(models_dir: &Path, file: HubFile) -> Option<PathBuf> {
    let path = cache_root(models_dir)
        .join(file.repo().folder_name())
        .join("snapshots")
        .join(file.revision)
        .join(file.file);
    path.is_file().then_some(path)
}

/// Whether every file both models load is already on disk. Never downloads.
pub fn models_present(models_dir: &Path) -> bool {
    embedding_files()
        .into_iter()
        .chain(reranker_files())
        .all(|f| cached_file(models_dir, f).is_some())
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

/// Local paths of `files`, in order. A file already on disk is used as is;
/// only a missing one goes through `fetch` (the network).
fn resolve_files(
    models_dir: &Path,
    files: [HubFile; 5],
    fetch: impl Fn(HubFile) -> Result<PathBuf, MemoryError>,
) -> Result<[PathBuf; 5], MemoryError> {
    let locate = |f: HubFile| match cached_file(models_dir, f) {
        Some(path) => Ok(path),
        None => fetch(f),
    };
    let [a, b, c, d, e] = files;
    Ok([locate(a)?, locate(b)?, locate(c)?, locate(d)?, locate(e)?])
}

/// Local paths of `files`, in order. Downloads the missing ones only when
/// `allow_download`; otherwise a missing file is `ModelsMissing`.
fn local_paths(
    models_dir: &Path,
    files: [HubFile; 5],
    allow_download: bool,
) -> Result<[PathBuf; 5], MemoryError> {
    let api = if allow_download {
        Some(hub_api(models_dir, true)?)
    } else {
        None
    };
    resolve_files(models_dir, files, |f| match &api {
        Some(api) => api.repo(f.repo()).get(f.file).map_err(model_err),
        None => Err(MemoryError::ModelsMissing),
    })
}

/// Reads the tokenizer files (paths in `TOKENIZER_FILES` order).
fn tokenizer_files(paths: &[PathBuf; 4]) -> Result<TokenizerFiles, MemoryError> {
    let read = |path: &PathBuf| std::fs::read(path).map_err(model_err);
    Ok(TokenizerFiles {
        tokenizer_file: read(&paths[0])?,
        config_file: read(&paths[1])?,
        special_tokens_map_file: read(&paths[2])?,
        tokenizer_config_file: read(&paths[3])?,
    })
}

fn load_embedder(models_dir: &Path, allow_download: bool) -> Result<TextEmbedding, MemoryError> {
    let [model, tok, config, special, tok_config] =
        local_paths(models_dir, embedding_files(), allow_download)?;
    let onnx = std::fs::read(&model).map_err(model_err)?;
    let tokenizer = tokenizer_files(&[tok, config, special, tok_config])?;
    TextEmbedding::try_new_from_user_defined(
        UserDefinedEmbeddingModel::new(onnx, tokenizer)
            .with_pooling(Pooling::Mean)
            .with_quantization(QuantizationMode::Dynamic),
        InitOptionsUserDefined::new(),
    )
    .map_err(model_err)
}

fn load_reranker(models_dir: &Path, allow_download: bool) -> Result<TextRerank, MemoryError> {
    let [model, tok, config, special, tok_config] =
        local_paths(models_dir, reranker_files(), allow_download)?;
    let tokenizer = tokenizer_files(&[tok, config, special, tok_config])?;
    TextRerank::try_new_from_user_defined(
        UserDefinedRerankingModel::new(OnnxSource::File(model), tokenizer),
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
        // Dynamic int8 quantization scales activations per run (padding
        // included), so each text gets its own run: a vector never depends on
        // which other texts were embedded with it.
        let mut vectors = Vec::with_capacity(texts.len());
        for text in texts {
            let embedded = model
                .embed(&[format!("{prefix}{text}")], None)
                .map_err(model_err)?;
            vectors.extend(embedded);
        }
        Ok(vectors)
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
        // One document per run: the int8 model quantizes activations per run
        // (padding included), so batching would make a score depend on the
        // other candidates. fastembed returns raw logits sorted by score;
        // restore document order.
        let results = model
            .rerank(query.to_string(), documents, false, Some(1))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn revisions_are_full_commit_ids() {
        for rev in [
            EMBEDDING_TOKENIZER_REVISION,
            EMBEDDING_ONNX_REVISION,
            RERANKER_REVISION,
        ] {
            assert_eq!(rev.len(), 40, "{rev}");
            assert!(
                rev.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f')),
                "{rev}"
            );
        }
    }

    #[test]
    fn every_file_is_pinned() {
        for f in embedding_files().into_iter().chain(reranker_files()) {
            assert_eq!(f.revision.len(), 40, "{}", f.repo);
        }
    }

    fn legacy_cache(root: &Path, other_rev: bool) -> std::io::Result<()> {
        for f in embedding_files().into_iter().chain(reranker_files()) {
            let repo = root.join(f.repo().folder_name());
            std::fs::create_dir_all(repo.join("refs"))?;
            std::fs::write(repo.join("refs").join("main"), f.revision)?;
            let rev = if other_rev {
                "0".repeat(40)
            } else {
                f.revision.to_string()
            };
            let path = repo.join("snapshots").join(rev).join(f.file);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(path, b"x")?;
        }
        Ok(())
    }

    #[test]
    fn refs_main_only_cache_resolves_without_fetching() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        legacy_cache(dir.path(), false)?;
        assert!(models_present(dir.path()));
        let paths = resolve_files(dir.path(), embedding_files(), |_| {
            Err(MemoryError::Model("fetch must not be called".into()))
        })?;
        assert!(paths.iter().all(|p| p.is_file()));
        Ok(())
    }

    #[test]
    fn differently_pinned_snapshot_is_not_present() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        legacy_cache(dir.path(), true)?;
        assert!(!models_present(dir.path()));
        let fetched = resolve_files(dir.path(), embedding_files(), |_| {
            Err(MemoryError::ModelsMissing)
        });
        assert!(fetched.is_err());
        Ok(())
    }
}

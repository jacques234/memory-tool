use super::error::MemoryError;

/// Embedding model. Returned vectors are normalized (norm 1).
pub trait Embedder {
    fn model_id(&self) -> &str;
    fn dimension(&self) -> usize;
    fn embed_passages(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, MemoryError>;
    fn embed_query(&self, text: &str) -> Result<Vec<f32>, MemoryError>;
}

/// Cross-encoder re-ranker: one score per document, same order, in [0, 1];
/// higher means more relevant.
pub trait Reranker {
    fn rerank(&self, query: &str, documents: &[String]) -> Result<Vec<f32>, MemoryError>;
}

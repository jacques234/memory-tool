use serde::Deserialize;
use serde_json::json;
use std::time::Duration;

pub type Error = Box<dyn std::error::Error + Send + Sync>;

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Clone)]
pub struct OllamaClient {
    client: reqwest::Client,
    base_url: String,
}

impl OllamaClient {
    pub fn new(base_url: &str) -> Result<Self, Error> {
        Self::with_timeout(base_url, DEFAULT_TIMEOUT)
    }

    pub fn from_env() -> Result<Self, Error> {
        let base_url =
            std::env::var("OLLAMA_HOST").unwrap_or_else(|_| "http://127.0.0.1:11434".to_string());
        Self::new(&base_url)
    }

    fn with_timeout(base_url: &str, timeout: Duration) -> Result<Self, Error> {
        let client = reqwest::Client::builder().timeout(timeout).build()?;
        Ok(Self {
            client,
            base_url: base_url.to_string(),
        })
    }

    pub async fn generate_embedding(&self, text: &str) -> Result<Vec<f32>, Error> {
        generate_embedding_with_client(&self.client, &self.base_url, text).await
    }

    pub async fn rerank_documents(
        &self,
        query: &str,
        documents: &[&str],
    ) -> Result<Vec<(usize, f64)>, Error> {
        rerank_documents_with_client(&self.client, &self.base_url, query, documents).await
    }
}

#[derive(Deserialize)]
struct EmbedResponse {
    embeddings: Vec<Vec<f32>>,
}

#[derive(Deserialize)]
struct GenerateResponse {
    response: String,
}

#[derive(Deserialize)]
struct RerankScores {
    scores: Vec<RerankScoreItem>,
}

#[derive(Deserialize)]
struct RerankScoreItem {
    index: usize,
    score: f64,
}

pub async fn generate_embedding(text: &str) -> Result<Vec<f32>, Error> {
    OllamaClient::from_env()?.generate_embedding(text).await
}

#[cfg(test)]
async fn generate_embedding_with_config(
    text: &str,
    base_url: &str,
    timeout: Duration,
) -> Result<Vec<f32>, Error> {
    OllamaClient::with_timeout(base_url, timeout)?
        .generate_embedding(text)
        .await
}

async fn generate_embedding_with_client(
    client: &reqwest::Client,
    base_url: &str,
    text: &str,
) -> Result<Vec<f32>, Error> {
    let response = client
        .post(format!("{base_url}/api/embed"))
        .json(&json!({
            "model": "nomic-embed-text",
            "input": text
        }))
        .send()
        .await?
        .error_for_status()?
        .json::<EmbedResponse>()
        .await?;

    response.embeddings.into_iter().next().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "Ollama returned no embeddings",
        )
        .into()
    })
}

async fn rerank_documents_with_client(
    client: &reqwest::Client,
    base_url: &str,
    query: &str,
    documents: &[&str],
) -> Result<Vec<(usize, f64)>, Error> {
    if documents.is_empty() {
        return Ok(Vec::new());
    }

    let model = std::env::var("OLLAMA_RERANK_MODEL").unwrap_or_else(|_| "qwen2.5:0.5b".to_string());

    let mut candidates_block = String::new();
    for (idx, doc) in documents.iter().enumerate() {
        candidates_block.push_str(&format!("[{idx}] {doc}\n\n"));
    }

    let prompt = format!(
        "You are a technical relevance and truthfulness reranker.\n\
Score each candidate document from 0.0 to 10.0 for the given query:\n\
- 8.0 to 10.0: Directly answers the query with an active, accepted technical fact or decision.\n\
- 3.0 to 7.9: Partially relevant technical context.\n\
- 0.0 to 2.9: Irrelevant to the query, or states that the option/technology was discarded, rejected, or not used (\"descartamos\", \"no usamos\", \"se rechazó\").\n\n\
Query: {query}\n\n\
Candidates:\n\
{candidates_block}\
Return JSON matching the schema with one {{index, score}} entry per candidate."
    );

    let response = client
        .post(format!("{base_url}/api/generate"))
        .json(&json!({
            "model": model,
            "prompt": prompt,
            "stream": false,
            "options": {
                "temperature": 0.0,
                "num_predict": 256
            },
            "format": {
                "type": "object",
                "properties": {
                    "scores": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "index": { "type": "integer" },
                                "score": { "type": "number" }
                            },
                            "required": ["index", "score"]
                        }
                    }
                },
                "required": ["scores"]
            }
        }))
        .send()
        .await?
        .error_for_status()?
        .json::<GenerateResponse>()
        .await?;

    let parsed: RerankScores = serde_json::from_str(&response.response)?;
    Ok(parsed
        .scores
        .into_iter()
        .map(|item| (item.index, item.score))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        net::TcpListener,
        thread,
        time::Duration,
    };

    #[tokio::test]
    async fn generate_embedding_times_out() -> Result<(), Error> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let address = listener.local_addr()?;
        let server = thread::spawn(move || {
            let _ = listener.accept();
            thread::sleep(Duration::from_millis(200));
        });

        let result = generate_embedding_with_config(
            "hello",
            &format!("http://{address}"),
            Duration::from_millis(25),
        )
        .await;
        assert!(result.is_err());

        server
            .join()
            .map_err(|_| std::io::Error::other("delayed server panicked"))?;
        Ok(())
    }

    #[tokio::test]
    async fn rerank_documents_parses_structured_scores() -> Result<(), Error> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let address = listener.local_addr()?;
        let body = json!({
            "model": "qwen2.5:0.5b",
            "response": "{\"scores\":[{\"index\":0,\"score\":1.5},{\"index\":1,\"score\":9.2}]}"
        })
        .to_string();

        let server = thread::spawn(move || -> Result<(), std::io::Error> {
            let (mut stream, _) = listener.accept()?;
            let mut buffer = [0_u8; 4096];
            let bytes_read = stream.read(&mut buffer)?;
            let req_str = String::from_utf8_lossy(&buffer[..bytes_read]);
            assert!(req_str.contains("POST /api/generate"));
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            stream.write_all(response.as_bytes())?;
            Ok(())
        });

        let client = OllamaClient::new(&format!("http://{address}"))?;
        let scores = client
            .rerank_documents(
                "¿TTL de Redis?",
                &["Descartamos Redis", "TTL 120s en Redis"],
            )
            .await?;
        assert_eq!(scores, vec![(0, 1.5), (1, 9.2)]);

        server
            .join()
            .map_err(|_| std::io::Error::other("mock server panicked"))??;
        Ok(())
    }
}

use serde::Deserialize;
use serde_json::json;
use std::time::Duration;

pub type Error = Box<dyn std::error::Error + Send + Sync>;

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);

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
}

#[derive(Deserialize)]
struct EmbedResponse {
    embeddings: Vec<Vec<f32>>,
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::{net::TcpListener, thread, time::Duration};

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
}

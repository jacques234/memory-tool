use serde::Serialize;
use serde_json::Value;
use std::{fmt, time::Duration};

pub type Error = Box<dyn std::error::Error + Send + Sync>;

const DEFAULT_BASE_URL: &str = "http://127.0.0.1:8088";
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(60);

/// Failure while calling the memory HTTP API.
#[derive(Debug)]
pub enum ApiError {
    /// The API answered with a non-success status; `message` is its `error` field or raw body.
    Status { status: u16, message: String },
    /// The request could not be sent or the response could not be read.
    Transport(String),
}

impl fmt::Display for ApiError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ApiError::Status { status, message } => {
                write!(formatter, "memory API returned {status}: {message}")
            }
            ApiError::Transport(message) => {
                write!(formatter, "memory API request failed: {message}")
            }
        }
    }
}

impl std::error::Error for ApiError {}

#[derive(Serialize)]
struct StoreBody<'a> {
    project_id: &'a str,
    content: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    metadata: Option<&'a Value>,
}

#[derive(Serialize)]
struct SearchBody<'a> {
    project_id: &'a str,
    query: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    limit: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    metadata: Option<&'a Value>,
}

/// HTTP client for the memory API (`POST /memory/store`, `POST /memory/search`).
#[derive(Clone)]
pub struct MemoryApiClient {
    client: reqwest::Client,
    base_url: String,
}

impl MemoryApiClient {
    pub fn new(base_url: &str) -> Result<Self, Error> {
        let client = reqwest::Client::builder()
            .timeout(DEFAULT_TIMEOUT)
            .build()?;
        Ok(Self {
            client,
            base_url: base_url.trim_end_matches('/').to_string(),
        })
    }

    /// Reads the base URL from `MEMORY_API_URL`, defaulting to `http://127.0.0.1:8088`.
    pub fn from_env() -> Result<Self, Error> {
        let base_url =
            std::env::var("MEMORY_API_URL").unwrap_or_else(|_| DEFAULT_BASE_URL.to_string());
        Self::new(&base_url)
    }

    pub async fn store(
        &self,
        project_id: &str,
        content: &str,
        metadata: Option<&Value>,
    ) -> Result<Value, ApiError> {
        let body = StoreBody {
            project_id,
            content,
            metadata,
        };
        self.post("/memory/store", &body).await
    }

    pub async fn search(
        &self,
        project_id: &str,
        query: &str,
        limit: Option<i64>,
        metadata: Option<&Value>,
    ) -> Result<Value, ApiError> {
        let body = SearchBody {
            project_id,
            query,
            limit,
            metadata,
        };
        self.post("/memory/search", &body).await
    }

    async fn post<T: Serialize>(&self, path: &str, body: &T) -> Result<Value, ApiError> {
        let response = self
            .client
            .post(format!("{}{path}", self.base_url))
            .json(body)
            .send()
            .await
            .map_err(|error| ApiError::Transport(error.to_string()))?;
        let status = response.status();
        let text = response
            .text()
            .await
            .map_err(|error| ApiError::Transport(error.to_string()))?;

        if !status.is_success() {
            let message = serde_json::from_str::<Value>(&text)
                .ok()
                .and_then(|value| {
                    value
                        .get("error")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                })
                .unwrap_or(text);
            return Err(ApiError::Status {
                status: status.as_u16(),
                message,
            });
        }

        serde_json::from_str(&text)
            .map_err(|error| ApiError::Transport(format!("invalid API response: {error}")))
    }
}

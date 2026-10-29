use serde_json::Value;
use uuid::Uuid;

#[derive(Debug, PartialEq)]
pub struct MemoryRecord {
    pub id: Uuid,
    pub project_id: String,
    pub content: String,
    pub embedding: Vec<f32>,
    pub metadata: Value,
}

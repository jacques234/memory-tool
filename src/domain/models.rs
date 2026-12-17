use serde::{Deserialize, Serialize};

use crate::domain::error::MemoryError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    #[default]
    Project,
    Decision,
    Gotcha,
    Command,
    Preference,
}

impl Kind {
    pub const ALL: [Kind; 5] = [
        Kind::Project,
        Kind::Decision,
        Kind::Gotcha,
        Kind::Command,
        Kind::Preference,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Project => "project",
            Kind::Decision => "decision",
            Kind::Gotcha => "gotcha",
            Kind::Command => "command",
            Kind::Preference => "preference",
        }
    }

    pub fn parse(s: &str) -> Result<Kind, MemoryError> {
        Kind::ALL
            .into_iter()
            .find(|k| k.as_str() == s)
            .ok_or_else(|| {
                MemoryError::InvalidInput(format!(
                    "kind inválido \"{s}\": usa project, decision, gotcha, command o preference"
                ))
            })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Memory {
    pub id: String,
    pub project_id: String,
    pub kind: Kind,
    pub content: String,
    pub metadata: serde_json::Value,
    /// RFC 3339, UTC.
    pub created_at: String,
    /// RFC 3339, UTC.
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct SearchHit {
    #[serde(flatten)]
    pub memory: Memory,
    pub score: f64,
}

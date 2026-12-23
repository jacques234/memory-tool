use serde::{Deserialize, Serialize};

use crate::domain::error::MemoryError;

/// Project id of the memories that apply to every project. `@` keeps it
/// apart from ordinary repository names.
pub const GLOBAL_PROJECT: &str = "@global";

/// Where a memory applies: one project, or all of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Scope {
    #[default]
    Project,
    Global,
}

impl Scope {
    pub const ALL: [Scope; 2] = [Scope::Project, Scope::Global];

    pub fn as_str(self) -> &'static str {
        match self {
            Scope::Project => "project",
            Scope::Global => "global",
        }
    }

    pub fn parse(text: &str) -> Result<Scope, MemoryError> {
        Scope::ALL
            .into_iter()
            .find(|scope| scope.as_str() == text)
            .ok_or_else(|| {
                MemoryError::InvalidInput(format!(
                    "scope inválido \"{text}\": usa project o global"
                ))
            })
    }
}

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

/// Where a memory is in its life. Only `Active` memories are searched and
/// injected by default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    #[default]
    Active,
    /// Replaced by a newer memory (`superseded_by`); kept as history.
    Superseded,
    /// In the trash until it is purged or restored.
    Deleted,
}

impl Status {
    pub const ALL: [Status; 3] = [Status::Active, Status::Superseded, Status::Deleted];

    pub fn as_str(self) -> &'static str {
        match self {
            Status::Active => "active",
            Status::Superseded => "superseded",
            Status::Deleted => "deleted",
        }
    }

    pub fn parse(s: &str) -> Result<Status, MemoryError> {
        Status::ALL
            .into_iter()
            .find(|status| status.as_str() == s)
            .ok_or_else(|| {
                MemoryError::InvalidInput(format!(
                    "status inválido \"{s}\": usa active, superseded o deleted"
                ))
            })
    }
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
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
    #[serde(default)]
    pub status: Status,
    /// Id of the memory that replaced this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub superseded_by: Option<String>,
    /// The memory records an alternative that was considered and turned down.
    #[serde(default, skip_serializing_if = "is_false")]
    pub rejected: bool,
    /// RFC 3339, UTC; when it went to the trash.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deleted_at: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SearchHit {
    #[serde(flatten)]
    pub memory: Memory,
    pub score: f64,
}

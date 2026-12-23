//! Export and import of memories as a JSON file.

use chrono::Utc;
use serde::{Deserialize, Serialize};

use crate::domain::error::MemoryError;
use crate::domain::models::{Memory, Status};
use crate::infrastructure::store::{ListFilter, Store};
use crate::services::memory_service::MemoryService;

pub const EXPORT_FORMAT: &str = "memory-tool-export";
/// Version 2 added status, superseded_by, rejected and deleted_at.
pub const EXPORT_VERSION: u32 = 2;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExportFile {
    pub format: String,
    pub version: u32,
    pub exported_at: String,
    pub memories: Vec<Memory>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImportReport {
    pub imported: usize,
    pub skipped: usize,
}

/// Active memories and the ones they replaced; the trash is left out.
pub fn export(store: &Store, project_id: Option<&str>) -> Result<ExportFile, MemoryError> {
    let memories = store.list_memories(&ListFilter {
        project_id: project_id.map(str::to_string),
        kind: None,
        limit: None,
        statuses: vec![Status::Active, Status::Superseded],
    })?;
    Ok(ExportFile {
        format: EXPORT_FORMAT.to_string(),
        version: EXPORT_VERSION,
        exported_at: Utc::now().to_rfc3339(),
        memories,
    })
}

fn invalid(msg: String) -> MemoryError {
    MemoryError::InvalidInput(msg)
}

/// Parses and validates an export file; nothing is accepted unless all of it is valid.
pub fn parse_export(text: &str) -> Result<ExportFile, MemoryError> {
    let file: ExportFile = serde_json::from_str(text)
        .map_err(|e| invalid(format!("archivo de importación no válido: {e}")))?;
    if file.format != EXPORT_FORMAT {
        return Err(invalid(format!(
            "formato \"{}\" no reconocido (se esperaba \"{EXPORT_FORMAT}\")",
            file.format
        )));
    }
    if file.version > EXPORT_VERSION {
        return Err(invalid(format!(
            "versión {} no soportada (máxima {EXPORT_VERSION})",
            file.version
        )));
    }
    for (i, m) in file.memories.iter().enumerate() {
        for (name, value) in [
            ("id", &m.id),
            ("project_id", &m.project_id),
            ("content", &m.content),
        ] {
            if value.trim().is_empty() {
                return Err(invalid(format!("memoria {i}: {name} vacío")));
            }
        }
        if !m.metadata.is_object() {
            return Err(invalid(format!("memoria {i}: metadata debe ser un objeto")));
        }
    }
    Ok(file)
}

pub fn import(service: &mut MemoryService, file: ExportFile) -> Result<ImportReport, MemoryError> {
    let mut report = ImportReport {
        imported: 0,
        skipped: 0,
    };
    for memory in file.memories {
        if service.import_memory(memory)? {
            report.imported += 1;
        } else {
            report.skipped += 1;
        }
    }
    Ok(report)
}

use std::fmt;

#[derive(Debug, Clone, PartialEq)]
pub enum MemoryError {
    InvalidInput(String),
    ProjectUnresolved,
    ModelsMissing,
    ModelMismatch { stored: String, expected: String },
    Model(String),
    Storage(String),
    Config(String),
}

impl fmt::Display for MemoryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidInput(s) | Self::Model(s) | Self::Storage(s) | Self::Config(s) => {
                f.write_str(s)
            }
            Self::ProjectUnresolved => f.write_str(
                "no se pudo deducir project_id: pásalo explícitamente con el nombre del repositorio",
            ),
            Self::ModelsMissing => f.write_str(
                "los modelos no están descargados: ejecuta \"memory-tool setup <agente>\" o \"memory-tool doctor\"",
            ),
            Self::ModelMismatch { stored, expected } => write!(
                f,
                "la base de datos se creó con el modelo {stored} y este binario usa {expected}; borra memory.db o usa la versión anterior"
            ),
        }
    }
}

impl std::error::Error for MemoryError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn models_missing_message_is_exact() {
        assert_eq!(
            MemoryError::ModelsMissing.to_string(),
            "los modelos no están descargados: ejecuta \"memory-tool setup <agente>\" o \"memory-tool doctor\""
        );
    }

    #[test]
    fn string_variants_display_inner_text() {
        assert_eq!(MemoryError::Storage("x".into()).to_string(), "x");
    }
}

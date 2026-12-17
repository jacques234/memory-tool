use std::path::{Path, PathBuf};

use crate::domain::error::MemoryError;

/// Data folder: `MEMORY_TOOL_HOME` if set and non-empty, else `~/.memory-tool`.
pub fn data_dir() -> Result<PathBuf, MemoryError> {
    if let Some(home) = std::env::var_os("MEMORY_TOOL_HOME") {
        if !home.is_empty() {
            return Ok(PathBuf::from(home));
        }
    }
    dirs::home_dir()
        .map(|h| h.join(".memory-tool"))
        .ok_or_else(|| MemoryError::Config("no se pudo determinar la carpeta personal".into()))
}

pub fn db_path(data_dir: &Path) -> PathBuf {
    data_dir.join("memory.db")
}

pub fn models_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("models")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derived_paths() {
        let base = Path::new("base");
        assert_eq!(db_path(base), base.join("memory.db"));
        assert_eq!(models_dir(base), base.join("models"));
    }
}

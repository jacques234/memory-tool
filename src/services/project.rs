use std::path::Path;

use serde_json::{json, Value};

use crate::domain::error::MemoryError;
use crate::domain::models::{Scope, GLOBAL_PROJECT};

pub const PROJECT_ENV: &str = "MEMORY_TOOL_PROJECT";

/// Adds `"scope": "global"` to every memory in `value` (an object, or objects
/// nested in arrays and objects) that applies to all projects.
pub fn label_scope(value: &mut Value) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(label_scope),
        Value::Object(map) => {
            map.values_mut().for_each(label_scope);
            if map.get("project_id").and_then(Value::as_str) == Some(GLOBAL_PROJECT) {
                map.insert("scope".into(), json!(Scope::Global.as_str()));
            }
        }
        _ => {}
    }
}

pub fn resolve_project(
    explicit: Option<&str>,
    env_value: Option<&str>,
    cwd: &Path,
) -> Result<String, MemoryError> {
    if let Some(value) = explicit {
        let value = value.trim();
        if value.is_empty() {
            return Err(MemoryError::InvalidInput(
                "project_id must not be empty".into(),
            ));
        }
        return Ok(value.to_string());
    }
    if let Some(value) = env_value.map(str::trim).filter(|v| !v.is_empty()) {
        return Ok(value.to_string());
    }
    cwd.ancestors()
        .find(|dir| dir.join(".git").exists())
        .and_then(Path::file_name)
        .map(|name| name.to_string_lossy().trim().to_string())
        .filter(|name| !name.is_empty())
        .ok_or(MemoryError::ProjectUnresolved)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn label_scope_marks_only_global_memories() {
        let mut value = json!({
            "project_id": "repo",
            "results": [
                {"id": "a", "project_id": "repo"},
                {"id": "b", "project_id": GLOBAL_PROJECT},
            ],
            "duplicate_of": {"id": "c", "project_id": GLOBAL_PROJECT},
        });
        label_scope(&mut value);
        assert_eq!(
            value,
            json!({
                "project_id": "repo",
                "results": [
                    {"id": "a", "project_id": "repo"},
                    {"id": "b", "project_id": GLOBAL_PROJECT, "scope": "global"},
                ],
                "duplicate_of": {"id": "c", "project_id": GLOBAL_PROJECT, "scope": "global"},
            })
        );
    }

    #[test]
    fn explicit_wins() -> TestResult {
        let got = resolve_project(Some("x"), Some("y"), Path::new("."))?;
        assert_eq!(got, "x");
        Ok(())
    }

    #[test]
    fn explicit_blank_is_invalid() {
        let got = resolve_project(Some("  "), Some("y"), Path::new("."));
        assert_eq!(
            got,
            Err(MemoryError::InvalidInput(
                "project_id must not be empty".into()
            ))
        );
    }

    #[test]
    fn env_used_when_no_explicit() -> TestResult {
        assert_eq!(resolve_project(None, Some(" y "), Path::new("."))?, "y");
        Ok(())
    }

    #[test]
    fn blank_env_is_ignored() -> TestResult {
        let dir = tempfile::tempdir()?;
        let repo = dir.path().join("mi-repo");
        fs::create_dir_all(repo.join(".git"))?;
        assert_eq!(resolve_project(None, Some("  "), &repo)?, "mi-repo");
        Ok(())
    }

    #[test]
    fn git_root_name_from_subfolder() -> TestResult {
        let dir = tempfile::tempdir()?;
        let repo = dir.path().join("mi-repo");
        fs::create_dir_all(repo.join(".git"))?;
        let cwd = repo.join("src").join("a");
        fs::create_dir_all(&cwd)?;
        assert_eq!(resolve_project(None, None, &cwd)?, "mi-repo");
        Ok(())
    }

    #[test]
    fn git_file_worktree_counts() -> TestResult {
        let dir = tempfile::tempdir()?;
        let repo = dir.path().join("wt");
        fs::create_dir_all(&repo)?;
        fs::write(repo.join(".git"), "gitdir: /elsewhere")?;
        assert_eq!(resolve_project(None, None, &repo)?, "wt");
        Ok(())
    }

    #[test]
    fn no_repo_is_error() -> TestResult {
        let dir = tempfile::tempdir()?;
        let got = resolve_project(None, None, dir.path());
        assert_eq!(got, Err(MemoryError::ProjectUnresolved));
        Ok(())
    }
}

//! Lo contrario de `setup`: quita memory-tool de un agente y, solo si se pide,
//! borra los datos.

use crate::domain::error::MemoryError;
use crate::infrastructure::agents::{unconfigure_with, Agent, RemovalOutcome};
use crate::infrastructure::hooks::{uninstall_instructions, uninstall_session_hook};
use crate::infrastructure::paths::{db_path, models_dir};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// Quita de `agent` el servidor MCP, el hook de inicio y las instrucciones, en
/// ese orden. Cada paso es independiente: si uno falla, los demás se hacen igual.
pub fn uninstall_agent(
    agent: Agent,
    home: &Path,
    path_var: &OsStr,
) -> [Result<RemovalOutcome, MemoryError>; 3] {
    [
        unconfigure_with(agent, home, path_var),
        uninstall_session_hook(agent, home),
        uninstall_instructions(agent, home),
    ]
}

fn data_err(path: &Path, e: &std::io::Error) -> MemoryError {
    MemoryError::Config(format!(
        "no se pudo borrar {}: {e}. Cierra las sesiones de los agentes (tienen la base de \
         datos abierta) y vuelve a ejecutar \"memory-tool uninstall --delete-data\"",
        path.display()
    ))
}

/// Archivos de la base de datos dentro de `data_dir`: `memory.db`, sus `-wal`
/// y `-shm`, y las copias que se guardan antes de migrar (`memory.db.v<N>.bak`).
fn database_files(data_dir: &Path) -> Result<Vec<PathBuf>, MemoryError> {
    let db = db_path(data_dir);
    let Some(db_name) = db.file_name().map(|n| n.to_string_lossy().into_owned()) else {
        return Ok(Vec::new());
    };
    let backup_prefix = format!("{db_name}.v");
    let entries = std::fs::read_dir(data_dir)
        .map_err(|e| MemoryError::Config(format!("{}: {e}", data_dir.display())))?;
    let mut files = Vec::new();
    for entry in entries {
        let entry =
            entry.map_err(|e| MemoryError::Config(format!("{}: {e}", data_dir.display())))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let is_backup = name.starts_with(&backup_prefix)
            && (name.ends_with(".bak") || name.ends_with(".bak.tmp"));
        let is_database = [
            db_name.clone(),
            format!("{db_name}-wal"),
            format!("{db_name}-shm"),
        ]
        .contains(&name);
        if is_database || is_backup {
            files.push(entry.path());
        }
    }
    files.sort();
    Ok(files)
}

/// Borra las memorias y los modelos de `data_dir` y devuelve lo que borró. Solo
/// toca lo que escribe memory-tool; la carpeta se borra si queda vacía, así que
/// un `MEMORY_TOOL_HOME` con otros archivos dentro los conserva.
pub fn delete_data(data_dir: &Path) -> Result<Vec<PathBuf>, MemoryError> {
    if !data_dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut removed = Vec::new();
    for file in database_files(data_dir)? {
        std::fs::remove_file(&file).map_err(|e| data_err(&file, &e))?;
        removed.push(file);
    }
    let models = models_dir(data_dir);
    if models.is_dir() {
        std::fs::remove_dir_all(&models).map_err(|e| data_err(&models, &e))?;
        removed.push(models);
    }
    // `remove_dir` solo borra carpetas vacías: si falla es que queda algo ajeno.
    if std::fs::remove_dir(data_dir).is_ok() {
        removed.push(data_dir.to_path_buf());
    }
    Ok(removed)
}

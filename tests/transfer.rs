mod common;

use common::{memory, service, TestError};
use memory_tool::domain::models::{Kind, Memory, Status};
use memory_tool::infrastructure::store::{ListFilter, Store};
use memory_tool::services::transfer::{
    export, import, parse_export, EXPORT_FORMAT, EXPORT_VERSION,
};
use serde_json::json;
use std::time::Duration;

fn seeded() -> Result<(tempfile::TempDir, Store), TestError> {
    let (dir, mut store) = common::temp_store("test-hash", 4)?;
    let mut a = memory("p1", "uno", json!({"a": 1}));
    a.kind = Kind::Decision;
    a.created_at = "2026-01-01T00:00:00+00:00".into();
    a.updated_at = "2026-01-02T00:00:00+00:00".into();
    let mut b = memory("p1", "dos", json!({}));
    b.kind = Kind::Gotcha;
    let c = memory("p2", "tres", json!({"x": "y"}));
    for m in [&a, &b, &c] {
        store.insert_memory(m, &[(m.content.clone(), vec![1.0, 0.0, 0.0, 0.0])])?;
    }
    Ok((dir, store))
}

fn all(store: &Store) -> Result<Vec<Memory>, TestError> {
    let mut v = store.list_memories(&ListFilter::default())?;
    v.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(v)
}

fn target_memories(dir: &tempfile::TempDir) -> Result<Vec<Memory>, TestError> {
    let path = dir.path().join("nested").join("memory.db");
    match Store::open_existing(&path, Duration::from_secs(5))? {
        Some(s) => all(&s),
        None => Ok(vec![]),
    }
}

#[test]
fn export_import_roundtrip() -> Result<(), TestError> {
    let (_d, a) = seeded()?;
    let file = export(&a, None)?;
    assert_eq!(file.memories.len(), 3);
    let text = serde_json::to_string_pretty(&file)?;
    let (dir, mut svc) = service(None)?;
    let report = import(&mut svc, parse_export(&text)?)?;
    assert_eq!((report.imported, report.skipped), (3, 0));
    assert_eq!(target_memories(&dir)?, all(&a)?);
    Ok(())
}

#[test]
fn reimport_skips_everything() -> Result<(), TestError> {
    let (_d, a) = seeded()?;
    let text = serde_json::to_string(&export(&a, None)?)?;
    let (_dir, mut svc) = service(None)?;
    import(&mut svc, parse_export(&text)?)?;
    let report = import(&mut svc, parse_export(&text)?)?;
    assert_eq!((report.imported, report.skipped), (0, 3));
    Ok(())
}

#[test]
fn export_filters_project() -> Result<(), TestError> {
    let (_d, a) = seeded()?;
    let file = export(&a, Some("p2"))?;
    assert_eq!(file.format, EXPORT_FORMAT);
    assert_eq!(file.memories.len(), 1);
    assert_eq!(file.memories[0].project_id, "p2");
    Ok(())
}

#[test]
fn invalid_import_writes_nothing() -> Result<(), TestError> {
    let (_d, a) = seeded()?;
    let base = serde_json::to_value(export(&a, None)?)?;
    let mut bad_kind = base.clone();
    bad_kind["memories"][2]["kind"] = json!("nota");
    let mut bad_format = base.clone();
    bad_format["format"] = json!("otro");
    let mut bad_version = base.clone();
    bad_version["version"] = json!(3);
    let mut empty_content = base.clone();
    empty_content["memories"][1]["content"] = json!("");
    for bad in [bad_kind, bad_format, bad_version, empty_content] {
        let (dir, mut svc) = service(None)?;
        let result = parse_export(&bad.to_string()).and_then(|f| import(&mut svc, f));
        assert!(result.is_err(), "should fail: {bad}");
        assert!(target_memories(&dir)?.is_empty());
    }
    assert!(parse_export("no es json").is_err());
    Ok(())
}

/// Store with one active memory, the one it replaced, a rejected one and one in the trash.
fn with_history() -> Result<(tempfile::TempDir, Store, [Memory; 4]), TestError> {
    let (dir, mut store) = common::temp_store("test-hash", 4)?;
    let chunk = |m: &Memory| vec![(m.content.clone(), vec![1.0, 0.0, 0.0, 0.0])];
    let old = memory("p1", "la cola usa sqs", json!({}));
    store.insert_memory(&old, &chunk(&old))?;
    let new = memory("p1", "la cola usa kafka", json!({}));
    store.insert_superseding(&new, &chunk(&new), &old.id)?;
    let mut rejected = memory("p1", "evaluamos rabbit y no va", json!({}));
    rejected.rejected = true;
    store.insert_memory(&rejected, &chunk(&rejected))?;
    let mut trashed = memory("p1", "nota tirada", json!({}));
    trashed.status = Status::Deleted;
    trashed.deleted_at = Some(chrono::Utc::now().to_rfc3339());
    store.insert_memory(&trashed, &chunk(&trashed))?;
    Ok((dir, store, [old, new, rejected, trashed]))
}

#[test]
fn export_keeps_the_history_and_leaves_the_trash_out() -> Result<(), TestError> {
    let (_d, store, [old, new, rejected, trashed]) = with_history()?;
    let file = export(&store, None)?;
    assert_eq!(file.version, EXPORT_VERSION);
    let ids: Vec<&str> = file.memories.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids.len(), 3);
    assert!(!ids.contains(&trashed.id.as_str()));

    let text = serde_json::to_string_pretty(&file)?;
    let (dir, mut svc) = service(None)?;
    let report = import(&mut svc, parse_export(&text)?)?;
    assert_eq!((report.imported, report.skipped), (3, 0));

    let path = dir.path().join("nested").join("memory.db");
    let target = Store::open_existing(&path, Duration::from_secs(5))?.ok_or("no db")?;
    let imported_old = target.get_memory(&old.id)?.ok_or("old")?;
    assert_eq!(imported_old.status, Status::Superseded);
    assert_eq!(imported_old.superseded_by.as_deref(), Some(new.id.as_str()));
    assert_eq!(
        target.get_memory(&new.id)?.ok_or("new")?.status,
        Status::Active
    );
    assert!(target.get_memory(&rejected.id)?.ok_or("rejected")?.rejected);
    Ok(())
}

#[test]
fn files_exported_before_the_lifecycle_import_as_active() -> Result<(), TestError> {
    let text = json!({
        "format": EXPORT_FORMAT,
        "version": 1,
        "exported_at": "2026-01-01T00:00:00+00:00",
        "memories": [{
            "id": "m1", "project_id": "p", "kind": "decision", "content": "x",
            "metadata": {}, "created_at": "2026-01-01T00:00:00+00:00",
            "updated_at": "2026-01-01T00:00:00+00:00"
        }]
    })
    .to_string();
    let file = parse_export(&text)?;
    assert_eq!(file.memories[0].status, Status::Active);
    assert!(!file.memories[0].rejected);
    Ok(())
}

#[test]
fn the_export_format_version_reflects_the_new_fields() {
    assert_eq!(EXPORT_VERSION, 2);
}

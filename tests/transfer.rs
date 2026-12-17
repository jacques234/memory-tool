mod common;

use common::{memory, service, TestError};
use memory_tool::domain::models::{Kind, Memory};
use memory_tool::infrastructure::store::{ListFilter, Store};
use memory_tool::services::transfer::{export, import, parse_export, EXPORT_FORMAT};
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
    bad_version["version"] = json!(2);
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

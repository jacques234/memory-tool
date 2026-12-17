mod common;

use chrono::{Duration, Utc};
use common::{service, service_with, FailingReranker, ScriptedReranker, TestError};
use memory_tool::domain::error::MemoryError;
use memory_tool::domain::models::{Kind, Memory, SearchHit};
use memory_tool::services::memory_service::{
    MemoryChanges, MemoryService, NewMemory, SearchFilter, StoreOutcome,
};
use memory_tool::services::ranking::SearchConfig;
use serde_json::{json, Value};

const P1: &str = "El servicio de facturacion procesa los cobros mensuales mediante una cola dedicada y reintenta los fallos tres veces antes de avisar.";
const P2: &str = "La base de datos de clientes se replica cada noche hacia el almacen analitico usando un trabajo programado con ventana de mantenimiento.";
const P3: &str = "El despliegue de la pasarela utiliza canary releases con un porcentaje inicial del cinco por ciento y rollback automatico ante errores.";

use memory_tool::services::memory_service::MAX_LIMIT;

fn new_memory<'a>(project: &'a str, content: &'a str, metadata: Option<Value>) -> NewMemory<'a> {
    NewMemory {
        project_id: project,
        content,
        kind: Kind::Project,
        metadata,
        force: true,
    }
}

fn stored(outcome: StoreOutcome) -> Result<Memory, MemoryError> {
    match outcome {
        StoreOutcome::Stored(memory) => Ok(memory),
        StoreOutcome::Duplicate(_) => Err(MemoryError::Storage("duplicado inesperado".into())),
    }
}

/// Stores without the duplicate check.
fn put(
    svc: &mut MemoryService,
    project: &str,
    content: &str,
    metadata: Option<Value>,
) -> Result<Memory, MemoryError> {
    stored(svc.store(new_memory(project, content, metadata))?)
}

fn put_at(
    svc: &mut MemoryService,
    project: &str,
    content: &str,
    metadata: Option<Value>,
    at: chrono::DateTime<Utc>,
) -> Result<Memory, MemoryError> {
    stored(svc.store_at(new_memory(project, content, metadata), at)?)
}

fn find(
    svc: &MemoryService,
    project: &str,
    query: &str,
    limit: usize,
    metadata: Option<Value>,
) -> Result<Vec<SearchHit>, MemoryError> {
    svc.search(
        project,
        query,
        limit,
        &SearchFilter {
            metadata,
            kind: None,
        },
    )
}

fn three_paragraphs() -> String {
    format!("{P1}\n\n{P2}\n\n{P3}")
}

#[test]
fn store_rejects_empty_inputs() -> Result<(), TestError> {
    let (_d, mut svc) = service(None)?;
    for (p, c) in [("", "x"), ("  ", "x"), ("p", ""), ("p", "   \n")] {
        assert!(matches!(
            put(&mut svc, p, c, None),
            Err(MemoryError::InvalidInput(_))
        ));
    }
    assert!(matches!(
        put(&mut svc, "p", "x", Some(json!([1]))),
        Err(MemoryError::InvalidInput(_))
    ));
    assert!(matches!(
        put(&mut svc, "p", "x", Some(json!("s"))),
        Err(MemoryError::InvalidInput(_))
    ));
    Ok(())
}

#[test]
fn store_returns_memory_and_creates_chunks() -> Result<(), TestError> {
    let (_d, mut svc) = service(None)?;
    let m = put(&mut svc, "proj", &three_paragraphs(), None)?;
    assert_eq!(m.metadata, json!({}));
    chrono::DateTime::parse_from_rfc3339(&m.created_at)?;
    let hits = find(
        &svc,
        "proj",
        "canary releases porcentaje inicial rollback",
        5,
        None,
    )?;
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].memory.id, m.id);
    Ok(())
}

#[test]
fn search_isolates_projects() -> Result<(), TestError> {
    let (_d, mut svc) = service(None)?;
    put(&mut svc, "A", P1, None)?;
    put(&mut svc, "B", P1, None)?;
    let hits = find(&svc, "A", "cola dedicada cobros mensuales", 10, None)?;
    assert_eq!(hits.len(), 1);
    assert!(hits.iter().all(|h| h.memory.project_id == "A"));
    Ok(())
}

#[test]
fn search_filters_metadata() -> Result<(), TestError> {
    let (_d, mut svc) = service(None)?;
    put(
        &mut svc,
        "p",
        "configuracion de pagos en produccion",
        Some(json!({"env":"prod"})),
    )?;
    let staging = put(
        &mut svc,
        "p",
        "configuracion de pagos en staging",
        Some(json!({"env":"staging"})),
    )?;
    let filter = json!({"env":"prod"});
    let hits = find(&svc, "p", "configuracion de pagos", 10, Some(filter))?;
    assert_eq!(hits.len(), 1);
    assert!(hits.iter().all(|h| h.memory.id != staging.id));
    Ok(())
}

#[test]
fn search_returns_parent_once() -> Result<(), TestError> {
    let (_d, mut svc) = service(None)?;
    let content = format!("{P3}\n\nEl despliegue de la pasarela tambien exige canary releases y rollback automatico en cada region.");
    let m = put(&mut svc, "p", &content, None)?;
    let hits = find(
        &svc,
        "p",
        "despliegue pasarela canary releases rollback",
        10,
        None,
    )?;
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].memory.id, m.id);
    assert_eq!(hits[0].memory.content, content);
    Ok(())
}

#[test]
fn lexical_rescues_exact_code() -> Result<(), TestError> {
    let (_d, mut svc) = service_with(
        None,
        SearchConfig {
            min_cosine: 0.99,
            ..Default::default()
        },
    )?;
    let m = put(
        &mut svc,
        "p",
        "El fallo ERR_PG_LOCK_9042 aparece al migrar la tabla de pagos.",
        None,
    )?;
    put(
        &mut svc,
        "p",
        "Otra nota sin relacion alguna sobre colores corporativos.",
        None,
    )?;
    let hits = find(&svc, "p", "ERR_PG_LOCK_9042", 5, None)?;
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].memory.id, m.id);
    Ok(())
}

#[test]
fn reranker_sees_matching_chunk() -> Result<(), TestError> {
    let (reranker, seen) = ScriptedReranker::new(&[]);
    let (_d, mut svc) = service(Some(Box::new(reranker)))?;
    put(&mut svc, "p", &three_paragraphs(), None)?;
    find(
        &svc,
        "p",
        "canary releases porcentaje inicial rollback",
        5,
        None,
    )?;
    let seen = seen.borrow();
    assert!(!seen.is_empty());
    assert!(seen.iter().any(|d| d.contains("canary releases")));
    assert!(seen.iter().all(|d| !d.contains("facturacion")));
    Ok(())
}

#[test]
fn reranker_filters_low_scores() -> Result<(), TestError> {
    let (reranker, _) = ScriptedReranker::new(&[("ZEBRA", 0.05), ("YAK", 0.9)]);
    let (_d, mut svc) = service(Some(Box::new(reranker)))?;
    put(&mut svc, "p", "alpha deploy guide ZEBRA", None)?;
    let b = put(&mut svc, "p", "alpha deploy guide YAK", None)?;
    let hits = find(&svc, "p", "alpha deploy guide", 5, None)?;
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].memory.id, b.id);
    Ok(())
}

#[test]
fn reranker_failure_falls_back() -> Result<(), TestError> {
    let (_d, mut svc) = service(Some(Box::new(FailingReranker)))?;
    let m = put(&mut svc, "p", P1, None)?;
    let hits = find(&svc, "p", "cola dedicada cobros mensuales", 5, None)?;
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].memory.id, m.id);
    Ok(())
}

fn recency_case(with_reranker: bool) -> Result<(), TestError> {
    let reranker: Option<Box<dyn memory_tool::domain::ports::Reranker>> = if with_reranker {
        let (r, _) = ScriptedReranker::new(&[("ZEBRA", 0.6), ("YAK", 0.6)]);
        Some(Box::new(r))
    } else {
        None
    };
    let (_d, mut svc) = service(reranker)?;
    put_at(
        &mut svc,
        "p",
        "alpha deploy guide ZEBRA",
        None,
        Utc::now() - Duration::days(90),
    )?;
    let recent = put(&mut svc, "p", "alpha deploy guide YAK", None)?;
    let hits = find(&svc, "p", "alpha deploy guide", 5, None)?;
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0].memory.id, recent.id);
    Ok(())
}

#[test]
fn recency_breaks_near_ties() -> Result<(), TestError> {
    recency_case(false)?;
    recency_case(true)
}

#[test]
fn recency_does_not_beat_relevance() -> Result<(), TestError> {
    let (reranker, _) = ScriptedReranker::new(&[("ZEBRA", 0.9), ("YAK", 0.4)]);
    let (_d, mut svc) = service(Some(Box::new(reranker)))?;
    let old = put_at(
        &mut svc,
        "p",
        "alpha deploy guide ZEBRA",
        None,
        Utc::now() - Duration::days(90),
    )?;
    put(&mut svc, "p", "alpha deploy guide YAK", None)?;
    let hits = find(&svc, "p", "alpha deploy guide", 5, None)?;
    assert_eq!(hits[0].memory.id, old.id);
    Ok(())
}

fn discarded_case(with_reranker: bool) -> Result<(), TestError> {
    // The re-ranker prefers the discarded proposal, as the real one does.
    let reranker: Option<Box<dyn memory_tool::domain::ports::Reranker>> = if with_reranker {
        let (r, _) = ScriptedReranker::new(&[("Kafka", 0.9), ("SQS", 0.6)]);
        Some(Box::new(r))
    } else {
        None
    };
    let (_d, mut svc) = service(reranker)?;
    let accepted = put(&mut svc, "p", "La cola de pagos usa SQS FIFO.", None)?;
    let discarded = put(
        &mut svc,
        "p",
        "Para la cola de pagos descartamos usar Kafka por su costo.",
        None,
    )?;
    let hits = find(&svc, "p", "¿Qué usamos para la cola de pagos?", 5, None)?;
    let ids: Vec<&str> = hits.iter().map(|h| h.memory.id.as_str()).collect();
    assert_eq!(ids, vec![accepted.id.as_str()]);
    // Asking about discarded options still finds them.
    let hits = find(
        &svc,
        "p",
        "¿Qué descartamos para la cola de pagos?",
        5,
        None,
    )?;
    assert!(hits.iter().any(|h| h.memory.id == discarded.id));
    Ok(())
}

#[test]
fn discarded_decision_is_filtered() -> Result<(), TestError> {
    discarded_case(true)?;
    discarded_case(false)
}

// Two paragraphs of >= 80 chars: two chunks. The first one matches the query
// best but mentions something discarded; the second one is the answer.
const MARKER_PARAGRAPH: &str = "Durante el incidente de la cola de pagos se descartó un problema de DNS en los servidores de la cola de pagos.";
const ANSWER_PARAGRAPH: &str = "La causa raíz del incidente fue un certificado TLS vencido en el balanceador interno de la plataforma.";

fn discarded_chunk_case(with_reranker: bool) -> Result<(), TestError> {
    let (reranker, seen) = ScriptedReranker::new(&[("TLS", 0.8)]);
    let reranker: Option<Box<dyn memory_tool::domain::ports::Reranker>> = if with_reranker {
        Some(Box::new(reranker))
    } else {
        None
    };
    let (_d, mut svc) = service(reranker)?;
    let postmortem = put(
        &mut svc,
        "p",
        &format!("{MARKER_PARAGRAPH}\n\n{ANSWER_PARAGRAPH}"),
        None,
    )?;
    let hits = find(&svc, "p", "incidente cola de pagos", 5, None)?;
    let ids: Vec<&str> = hits.iter().map(|h| h.memory.id.as_str()).collect();
    assert_eq!(ids, vec![postmortem.id.as_str()]);
    if with_reranker {
        // The memory is represented by its neutral chunk.
        let seen = seen.borrow();
        assert_eq!(seen.as_slice(), [ANSWER_PARAGRAPH.to_string()]);
    }
    Ok(())
}

#[test]
fn discarded_chunk_falls_back_to_next_chunk() -> Result<(), TestError> {
    discarded_chunk_case(true)?;
    discarded_chunk_case(false)
}

#[test]
fn limit_is_honored_above_five() -> Result<(), TestError> {
    let (_d, mut svc) = service(None)?;
    for i in 0..12 {
        put(
            &mut svc,
            "p",
            &format!("alpha deploy guide numero{i}"),
            None,
        )?;
    }
    assert_eq!(find(&svc, "p", "alpha deploy guide", 10, None)?.len(), 10);
    Ok(())
}

#[test]
fn limit_is_clamped() -> Result<(), TestError> {
    let (_d, mut svc) = service(None)?;
    put(&mut svc, "p", "alpha deploy guide", None)?;
    assert!(matches!(
        find(&svc, "p", "alpha", 0, None),
        Err(MemoryError::InvalidInput(_))
    ));
    assert!(find(&svc, "p", "alpha", 500, None)?.len() <= MAX_LIMIT);
    Ok(())
}

#[test]
fn delete_removes_from_search() -> Result<(), TestError> {
    let (_d, mut svc) = service(None)?;
    let m = put(&mut svc, "p", "alpha deploy guide", None)?;
    assert_eq!(find(&svc, "p", "alpha deploy guide", 5, None)?.len(), 1);
    assert!(svc.delete(&m.id)?);
    assert!(find(&svc, "p", "alpha deploy guide", 5, None)?.is_empty());
    assert!(!svc.delete("no-such-id")?);
    Ok(())
}

#[test]
fn search_with_fts_syntax_does_not_error() -> Result<(), TestError> {
    let (_d, mut svc) = service(None)?;
    put(&mut svc, "p", "foo bar baz", None)?;
    assert!(find(&svc, "p", "foo\" OR * (bar:", 5, None).is_ok());
    Ok(())
}

fn checked(
    svc: &mut MemoryService,
    project: &str,
    content: &str,
    kind: Kind,
    force: bool,
) -> Result<StoreOutcome, MemoryError> {
    svc.store(NewMemory {
        project_id: project,
        content,
        kind,
        metadata: None,
        force,
    })
}

#[test]
fn same_content_is_reported_as_duplicate() -> Result<(), TestError> {
    let (_d, mut svc) = service(None)?;
    let StoreOutcome::Stored(first) = checked(&mut svc, "p", P1, Kind::Project, false)? else {
        return Err("la primera debía guardarse".into());
    };
    let StoreOutcome::Duplicate(dup) = checked(&mut svc, "p", P1, Kind::Project, false)? else {
        return Err("la segunda debía ser duplicado".into());
    };
    assert_eq!(dup.memory.id, first.id);
    assert!(dup.similarity >= 0.99);
    assert_eq!(find(&svc, "p", "cola dedicada cobros", 10, None)?.len(), 1);
    Ok(())
}

#[test]
fn force_stores_duplicate() -> Result<(), TestError> {
    let (_d, mut svc) = service(None)?;
    checked(&mut svc, "p", P1, Kind::Project, false)?;
    let outcome = checked(&mut svc, "p", P1, Kind::Project, true)?;
    assert!(matches!(outcome, StoreOutcome::Stored(_)));
    assert_eq!(find(&svc, "p", "cola dedicada cobros", 10, None)?.len(), 2);
    Ok(())
}

#[test]
fn duplicate_check_is_per_project() -> Result<(), TestError> {
    let (_d, mut svc) = service(None)?;
    checked(&mut svc, "a", P1, Kind::Project, false)?;
    let outcome = checked(&mut svc, "b", P1, Kind::Project, false)?;
    assert!(matches!(outcome, StoreOutcome::Stored(_)));
    Ok(())
}

#[test]
fn distinct_content_is_stored() -> Result<(), TestError> {
    let (_d, mut svc) = service(None)?;
    checked(&mut svc, "p", P1, Kind::Project, false)?;
    let outcome = checked(&mut svc, "p", "zorro naranja salta", Kind::Project, false)?;
    assert!(matches!(outcome, StoreOutcome::Stored(_)));
    Ok(())
}

#[test]
fn update_changes_content_and_search_follows() -> Result<(), TestError> {
    let (_d, mut svc) = service(None)?;
    let old = put_at(
        &mut svc,
        "p",
        "plantilla vieja ZEBRA",
        None,
        Utc::now() - Duration::days(1),
    )?;
    let updated = svc.update(
        &old.id,
        MemoryChanges {
            content: Some("plantilla nueva YAK".into()),
            ..Default::default()
        },
    )?;
    assert_eq!(updated.id, old.id);
    assert_eq!(updated.project_id, old.project_id);
    assert_eq!(updated.created_at, old.created_at);
    assert!(updated.updated_at > old.updated_at);
    assert_eq!(updated.content, "plantilla nueva YAK");
    let hits = find(&svc, "p", "plantilla nueva YAK", 5, None)?;
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].memory.content, "plantilla nueva YAK");
    assert!(find(&svc, "p", "ZEBRA", 5, None)?.is_empty());
    Ok(())
}

#[test]
fn update_unknown_id_fails() -> Result<(), TestError> {
    let (_d, mut svc) = service(None)?;
    let result = svc.update(
        "no-such-id",
        MemoryChanges {
            kind: Some(Kind::Gotcha),
            ..Default::default()
        },
    );
    assert!(matches!(result, Err(MemoryError::InvalidInput(m)) if m.contains("no-such-id")));
    Ok(())
}

#[test]
fn update_requires_a_change() -> Result<(), TestError> {
    let (_d, mut svc) = service(None)?;
    let m = put(&mut svc, "p", "algo", None)?;
    assert!(matches!(
        svc.update(&m.id, MemoryChanges::default()),
        Err(MemoryError::InvalidInput(_))
    ));
    Ok(())
}

#[test]
fn update_rejects_blank_content() -> Result<(), TestError> {
    let (_d, mut svc) = service(None)?;
    let m = put(&mut svc, "p", "algo", None)?;
    let result = svc.update(
        &m.id,
        MemoryChanges {
            content: Some("   ".into()),
            ..Default::default()
        },
    );
    assert!(matches!(result, Err(MemoryError::InvalidInput(_))));
    let result = svc.update(
        &m.id,
        MemoryChanges {
            metadata: Some(json!([1])),
            ..Default::default()
        },
    );
    assert!(matches!(result, Err(MemoryError::InvalidInput(_))));
    Ok(())
}

#[test]
fn search_filters_by_kind() -> Result<(), TestError> {
    let (_d, mut svc) = service(None)?;
    checked(
        &mut svc,
        "p",
        "usamos SQS para la cola",
        Kind::Project,
        false,
    )?;
    let StoreOutcome::Stored(decision) = checked(
        &mut svc,
        "p",
        "usamos SQS para la cola",
        Kind::Decision,
        true,
    )?
    else {
        return Err("debía guardarse".into());
    };
    let filter = SearchFilter {
        metadata: None,
        kind: Some(Kind::Decision),
    };
    let hits = svc.search("p", "usamos SQS para la cola", 10, &filter)?;
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].memory.id, decision.id);
    Ok(())
}

#[test]
fn recency_uses_updated_at() -> Result<(), TestError> {
    let (reranker, _) = ScriptedReranker::new(&[("ZEBRA", 0.6), ("YAK", 0.6)]);
    let (_d, mut svc) = service(Some(Box::new(reranker)))?;
    let long_ago = Utc::now() - Duration::days(300);
    put_at(&mut svc, "p", "alpha deploy guide YAK", None, long_ago)?;
    let touched = put_at(&mut svc, "p", "alpha deploy guide ZEBRA", None, long_ago)?;
    svc.update(
        &touched.id,
        MemoryChanges {
            kind: Some(Kind::Decision),
            ..Default::default()
        },
    )?;
    let hits = find(&svc, "p", "alpha deploy guide", 5, None)?;
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0].memory.id, touched.id);
    Ok(())
}

#[test]
fn import_skips_existing_id_and_same_content() -> Result<(), TestError> {
    let (_d, mut svc) = service(None)?;
    let existing = put(&mut svc, "p", "contenido existente", None)?;
    // Same id.
    let same_id = Memory {
        content: "otro contenido distinto".into(),
        ..existing.clone()
    };
    assert!(!svc.import_memory(same_id)?);
    // Same content, new id.
    let same_content = Memory {
        id: "otro-id".into(),
        ..existing.clone()
    };
    assert!(!svc.import_memory(same_content)?);
    // New memory keeps every field.
    let fresh = Memory {
        id: "id-nuevo".into(),
        kind: Kind::Gotcha,
        content: "contenido importado".into(),
        metadata: json!({"a": 1}),
        created_at: "2024-01-01T00:00:00+00:00".into(),
        updated_at: "2024-02-01T00:00:00+00:00".into(),
        ..existing
    };
    assert!(svc.import_memory(fresh.clone())?);
    let hits = svc.search(
        "p",
        "contenido importado",
        5,
        &SearchFilter {
            metadata: None,
            kind: Some(Kind::Gotcha),
        },
    )?;
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].memory, fresh);
    Ok(())
}

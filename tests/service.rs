mod common;

use chrono::{Duration, Utc};
use common::{service, service_with, FailingReranker, ScriptedReranker, TestError};
use memory_tool::domain::error::MemoryError;
use memory_tool::domain::models::{Kind, Memory, SearchHit, Status, GLOBAL_PROJECT};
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
        supersedes: None,
        rejected: false,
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
            ..Default::default()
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

fn kafka_first_reranker(
    with_reranker: bool,
) -> Option<Box<dyn memory_tool::domain::ports::Reranker>> {
    // The re-ranker prefers the rejected proposal, as the real one does.
    if with_reranker {
        let (r, _) = ScriptedReranker::new(&[("Kafka", 0.9), ("SQS", 0.6)]);
        Some(Box::new(r))
    } else {
        None
    }
}

fn put_rejected(
    svc: &mut MemoryService,
    project: &str,
    content: &str,
) -> Result<Memory, MemoryError> {
    stored(svc.store(NewMemory {
        rejected: true,
        ..new_memory(project, content, None)
    })?)
}

fn rejected_case(with_reranker: bool) -> Result<(), TestError> {
    let (_d, mut svc) = service(kafka_first_reranker(with_reranker))?;
    let accepted = put(&mut svc, "p", "La cola de pagos usa SQS FIFO.", None)?;
    let rejected = put_rejected(
        &mut svc,
        "p",
        "Para la cola de pagos evaluamos Kafka y no va.",
    )?;
    let hits = find(&svc, "p", "¿Qué usamos para la cola de pagos?", 5, None)?;
    let ids: Vec<&str> = hits.iter().map(|h| h.memory.id.as_str()).collect();
    assert_eq!(ids, vec![accepted.id.as_str(), rejected.id.as_str()]);
    assert!(!hits[0].memory.rejected);
    assert!(hits[1].memory.rejected);
    Ok(())
}

#[test]
fn rejected_memories_come_after_accepted_ones() -> Result<(), TestError> {
    rejected_case(true)?;
    rejected_case(false)
}

#[test]
fn wording_alone_does_not_hide_a_memory() -> Result<(), TestError> {
    let (_d, mut svc) = service(None)?;
    let m = put(
        &mut svc,
        "p",
        "Para la cola de pagos descartamos usar Kafka por su costo.",
        None,
    )?;
    let hits = find(&svc, "p", "¿Qué usamos para la cola de pagos?", 5, None)?;
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].memory.id, m.id);
    assert!(!hits[0].memory.rejected);
    Ok(())
}

#[test]
fn an_accepted_memory_takes_the_only_slot_over_a_rejected_one() -> Result<(), TestError> {
    // The trap the re-ranker falls into: it scores the rejected proposal higher.
    let (_d, mut svc) = service(kafka_first_reranker(true))?;
    let accepted = put(&mut svc, "p", "La cola de pagos usa SQS FIFO.", None)?;
    put_rejected(
        &mut svc,
        "p",
        "Para la cola de pagos evaluamos Kafka y no va.",
    )?;
    let hits = find(&svc, "p", "¿Qué usamos para la cola de pagos?", 1, None)?;
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].memory.id, accepted.id);
    Ok(())
}

#[test]
fn rejected_memories_are_still_found_when_nothing_accepted_matches() -> Result<(), TestError> {
    let (_d, mut svc) = service(None)?;
    let rejected = put_rejected(
        &mut svc,
        "p",
        "Para la cola de pagos evaluamos Kafka y no va.",
    )?;
    let hits = find(&svc, "p", "cola de pagos Kafka", 1, None)?;
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].memory.id, rejected.id);
    Ok(())
}

fn superseding<'a>(project: &'a str, content: &'a str, old: &'a str) -> NewMemory<'a> {
    NewMemory {
        force: false,
        supersedes: Some(old),
        ..new_memory(project, content, None)
    }
}

fn find_with_history(
    svc: &MemoryService,
    project: &str,
    query: &str,
) -> Result<Vec<SearchHit>, MemoryError> {
    svc.search(
        project,
        query,
        10,
        &SearchFilter {
            include_superseded: true,
            ..Default::default()
        },
    )
}

#[test]
fn superseding_replaces_the_old_memory_in_search() -> Result<(), TestError> {
    let (_d, mut svc) = service(None)?;
    let old = put(&mut svc, "p", "La cola de pagos usa SQS FIFO.", None)?;
    let new = stored(svc.store(superseding(
        "p",
        "La cola de pagos pasa a Kafka por volumen.",
        &old.id,
    ))?)?;
    assert_eq!(new.status, Status::Active);

    let hits = find(&svc, "p", "cola de pagos", 5, None)?;
    let ids: Vec<&str> = hits.iter().map(|h| h.memory.id.as_str()).collect();
    assert_eq!(ids, vec![new.id.as_str()]);

    let history = find_with_history(&svc, "p", "cola de pagos")?;
    let replaced = history
        .iter()
        .find(|h| h.memory.id == old.id)
        .ok_or("la reemplazada debía salir en el historial")?;
    assert_eq!(replaced.memory.status, Status::Superseded);
    assert_eq!(
        replaced.memory.superseded_by.as_deref(),
        Some(new.id.as_str())
    );
    Ok(())
}

#[test]
fn superseding_is_not_blocked_as_a_duplicate_of_what_it_replaces() -> Result<(), TestError> {
    let (_d, mut svc) = service(None)?;
    let old = put(&mut svc, "p", P1, None)?;
    let other = put(&mut svc, "p", P2, None)?;
    // Same text as the memory it replaces: stored.
    let outcome = svc.store(superseding("p", P1, &old.id))?;
    assert!(matches!(outcome, StoreOutcome::Stored(_)));
    // Same text as a different active memory: still a duplicate.
    let StoreOutcome::Duplicate(dup) = svc.store(superseding("p", P1, &other.id[..8]))? else {
        return Err("no debía reemplazar: otra vigente dice lo mismo".into());
    };
    assert_ne!(dup.memory.id, other.id);
    Ok(())
}

#[test]
fn superseding_accepts_the_short_id() -> Result<(), TestError> {
    let (_d, mut svc) = service(None)?;
    let old = put(&mut svc, "p", "La cola de pagos usa SQS FIFO.", None)?;
    let new = stored(svc.store(superseding(
        "p",
        "La cola de pagos pasa a Kafka por volumen.",
        &old.id[..8],
    ))?)?;
    let history = find_with_history(&svc, "p", "cola de pagos")?;
    assert!(history.iter().any(
        |h| h.memory.id == old.id && h.memory.superseded_by.as_deref() == Some(new.id.as_str())
    ));
    Ok(())
}

#[test]
fn superseding_needs_an_active_memory_of_the_same_project() -> Result<(), TestError> {
    let (_d, mut svc) = service(None)?;
    let other_project = put(&mut svc, "q", "La cola de pagos usa SQS FIFO.", None)?;
    let old = put(&mut svc, "p", "El despliegue es manual.", None)?;
    stored(svc.store(superseding("p", "El despliegue es automático.", &old.id))?)?;

    for target in ["no-such-id", other_project.id.as_str(), old.id.as_str()] {
        let res = svc.store(superseding("p", "Texto nuevo sin relación alguna.", target));
        assert!(
            matches!(res, Err(MemoryError::InvalidInput(_))),
            "{target} debía rechazarse"
        );
    }
    assert_eq!(
        find(&svc, "p", "Texto nuevo sin relación", 5, None)?.len(),
        0
    );
    Ok(())
}

#[test]
fn duplicate_check_ignores_superseded_and_trashed_memories() -> Result<(), TestError> {
    let (_d, mut svc) = service(None)?;
    let first = put(&mut svc, "p", P1, None)?;
    stored(svc.store(superseding("p", P2, &first.id))?)?;
    let outcome = checked(&mut svc, "p", P1, Kind::Project, false)?;
    assert!(matches!(outcome, StoreOutcome::Stored(_)));

    let trashed = put(&mut svc, "p", P3, None)?;
    assert!(svc.delete(&trashed.id)?);
    let outcome = checked(&mut svc, "p", P3, Kind::Project, false)?;
    assert!(matches!(outcome, StoreOutcome::Stored(_)));
    Ok(())
}

#[test]
fn delete_sends_to_the_trash_and_restore_brings_it_back() -> Result<(), TestError> {
    let (_d, mut svc) = service(None)?;
    let m = put(&mut svc, "p", "alpha deploy guide", None)?;
    assert!(svc.delete(&m.id[..8])?);
    assert!(find(&svc, "p", "alpha deploy guide", 5, None)?.is_empty());
    assert!(find_with_history(&svc, "p", "alpha deploy guide")?.is_empty());
    // Already in the trash.
    assert!(!svc.delete(&m.id)?);

    let restored = svc.update(
        &m.id,
        MemoryChanges {
            restore: true,
            ..Default::default()
        },
    )?;
    assert_eq!(restored.status, Status::Active);
    assert_eq!(restored.deleted_at, None);
    assert_eq!(find(&svc, "p", "alpha deploy guide", 5, None)?.len(), 1);
    Ok(())
}

#[test]
fn purge_erases_for_good() -> Result<(), TestError> {
    let (_d, mut svc) = service(None)?;
    let m = put(&mut svc, "p", "alpha deploy guide", None)?;
    assert!(svc.purge(&m.id)?);
    assert!(!svc.purge(&m.id)?);
    let res = svc.update(
        &m.id,
        MemoryChanges {
            restore: true,
            ..Default::default()
        },
    );
    assert!(matches!(res, Err(MemoryError::InvalidInput(_))));
    Ok(())
}

#[test]
fn a_trashed_memory_cannot_be_edited_without_restoring_it() -> Result<(), TestError> {
    let (_d, mut svc) = service(None)?;
    let m = put(&mut svc, "p", "alpha deploy guide", None)?;
    svc.delete(&m.id)?;
    let res = svc.update(
        &m.id,
        MemoryChanges {
            content: Some("beta deploy guide".into()),
            ..Default::default()
        },
    );
    match res {
        Err(MemoryError::InvalidInput(msg)) => assert!(msg.contains("papelera"), "{msg}"),
        other => return Err(format!("esperaba InvalidInput, llegó {other:?}").into()),
    }
    // Restoring and editing in one call is fine.
    let edited = svc.update(
        &m.id,
        MemoryChanges {
            content: Some("beta deploy guide".into()),
            restore: true,
            ..Default::default()
        },
    )?;
    assert_eq!(edited.status, Status::Active);
    assert_eq!(find(&svc, "p", "beta deploy guide", 5, None)?.len(), 1);
    Ok(())
}

#[test]
fn restoring_a_superseded_memory_makes_it_active_again() -> Result<(), TestError> {
    let (_d, mut svc) = service(None)?;
    let old = put(&mut svc, "p", "El despliegue es manual.", None)?;
    stored(svc.store(superseding("p", "La base de datos es Postgres.", &old.id))?)?;
    let restored = svc.update(
        &old.id,
        MemoryChanges {
            restore: true,
            ..Default::default()
        },
    )?;
    assert_eq!(restored.status, Status::Active);
    assert_eq!(restored.superseded_by, None);
    assert_eq!(find(&svc, "p", "despliegue manual", 5, None)?.len(), 1);
    Ok(())
}

#[test]
fn update_sets_and_clears_the_rejected_flag() -> Result<(), TestError> {
    let (_d, mut svc) = service(None)?;
    let m = put(&mut svc, "p", "Evaluamos Kafka para pagos y no va.", None)?;
    let flagged = svc.update(
        &m.id[..8],
        MemoryChanges {
            rejected: Some(true),
            ..Default::default()
        },
    )?;
    assert!(flagged.rejected);
    assert_eq!(flagged.id, m.id);
    let cleared = svc.update(
        &m.id,
        MemoryChanges {
            rejected: Some(false),
            ..Default::default()
        },
    )?;
    assert!(!cleared.rejected);
    Ok(())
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
        supersedes: None,
        rejected: false,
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
        ..Default::default()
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
            ..Default::default()
        },
    )?;
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].memory, fresh);
    Ok(())
}

const PREF: &str = "El usuario prefiere commits convencionales en ingles y sin trailers.";

#[test]
fn project_search_includes_global_memories() -> Result<(), TestError> {
    let (_d, mut svc) = service(None)?;
    let global = put(&mut svc, GLOBAL_PROJECT, PREF, None)?;
    let local = put(
        &mut svc,
        "p",
        "En este repo los commits pasan por un hook.",
        None,
    )?;
    put(&mut svc, "q", "Los commits de q van firmados.", None)?;

    let hits = find(&svc, "p", "commits", 5, None)?;
    let mut ids: Vec<&str> = hits.iter().map(|h| h.memory.id.as_str()).collect();
    ids.sort_unstable();
    let mut expected = vec![global.id.as_str(), local.id.as_str()];
    expected.sort_unstable();
    assert_eq!(ids, expected);

    // Any other project sees the same global memory.
    let other = find(&svc, "sin-memorias", "commits convencionales", 5, None)?;
    assert_eq!(other.len(), 1);
    assert_eq!(other[0].memory.id, global.id);
    assert_eq!(other[0].memory.project_id, GLOBAL_PROJECT);
    Ok(())
}

#[test]
fn global_search_returns_only_global_memories() -> Result<(), TestError> {
    let (_d, mut svc) = service(None)?;
    let global = put(&mut svc, GLOBAL_PROJECT, PREF, None)?;
    put(
        &mut svc,
        "p",
        "En este repo los commits pasan por un hook.",
        None,
    )?;
    let hits = find(&svc, GLOBAL_PROJECT, "commits", 5, None)?;
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].memory.id, global.id);
    Ok(())
}

#[test]
fn filters_apply_to_global_memories_too() -> Result<(), TestError> {
    let (_d, mut svc) = service(None)?;
    put(&mut svc, GLOBAL_PROJECT, PREF, Some(json!({"tema": "git"})))?;
    let hits = find(&svc, "p", "commits", 5, Some(json!({"tema": "otro"})))?;
    assert!(hits.is_empty());
    let hits = find(&svc, "p", "commits", 5, Some(json!({"tema": "git"})))?;
    assert_eq!(hits.len(), 1);
    Ok(())
}

#[test]
fn a_global_memory_is_a_duplicate_in_any_project() -> Result<(), TestError> {
    let (_d, mut svc) = service(None)?;
    let global = put(&mut svc, GLOBAL_PROJECT, PREF, None)?;
    let outcome = svc.store(NewMemory {
        force: false,
        ..new_memory("p", PREF, None)
    })?;
    match outcome {
        StoreOutcome::Duplicate(d) => assert_eq!(d.memory.id, global.id),
        StoreOutcome::Stored(_) => return Err("debía ser un duplicado de la global".into()),
    }
    Ok(())
}

#[test]
fn update_promotes_a_memory_to_global() -> Result<(), TestError> {
    let (_d, mut svc) = service(None)?;
    let m = put(&mut svc, "p", PREF, None)?;
    assert!(find(&svc, "q", "commits convencionales", 5, None)?.is_empty());
    let promoted = svc.update(
        &m.id,
        MemoryChanges {
            make_global: true,
            ..Default::default()
        },
    )?;
    assert_eq!(promoted.id, m.id);
    assert_eq!(promoted.project_id, GLOBAL_PROJECT);
    assert_eq!(promoted.created_at, m.created_at);
    let hits = find(&svc, "q", "commits convencionales", 5, None)?;
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].memory.id, m.id);
    // It is still found from the project it came from, once.
    assert_eq!(find(&svc, "p", "commits convencionales", 5, None)?.len(), 1);
    Ok(())
}

#[test]
fn a_global_memory_is_replaced_only_by_another_global_one() -> Result<(), TestError> {
    let (_d, mut svc) = service(None)?;
    let global = put(&mut svc, GLOBAL_PROJECT, PREF, None)?;
    let from_project = svc.store(NewMemory {
        supersedes: Some(&global.id),
        ..new_memory("p", "Ahora los commits van en espanol.", None)
    });
    match from_project {
        Err(MemoryError::InvalidInput(msg)) => assert!(msg.contains("global"), "{msg}"),
        other => return Err(format!("debía rechazarse: {other:?}").into()),
    }
    let newer = stored(svc.store(NewMemory {
        supersedes: Some(&global.id),
        ..new_memory(GLOBAL_PROJECT, "Ahora los commits van en espanol.", None)
    })?)?;
    let hits = find(&svc, "p", "commits", 5, None)?;
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].memory.id, newer.id);
    Ok(())
}

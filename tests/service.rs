mod common;

use chrono::{Duration, Utc};
use common::{service, service_with, FailingReranker, ScriptedReranker, TestError};
use memory_tool::domain::error::MemoryError;
use memory_tool::services::memory_service::MAX_LIMIT;
use memory_tool::services::ranking::SearchConfig;
use serde_json::json;

const P1: &str = "El servicio de facturacion procesa los cobros mensuales mediante una cola dedicada y reintenta los fallos tres veces antes de avisar.";
const P2: &str = "La base de datos de clientes se replica cada noche hacia el almacen analitico usando un trabajo programado con ventana de mantenimiento.";
const P3: &str = "El despliegue de la pasarela utiliza canary releases con un porcentaje inicial del cinco por ciento y rollback automatico ante errores.";

fn three_paragraphs() -> String {
    format!("{P1}\n\n{P2}\n\n{P3}")
}

#[test]
fn store_rejects_empty_inputs() -> Result<(), TestError> {
    let (_d, mut svc) = service(None)?;
    for (p, c) in [("", "x"), ("  ", "x"), ("p", ""), ("p", "   \n")] {
        assert!(matches!(
            svc.store(p, c, None),
            Err(MemoryError::InvalidInput(_))
        ));
    }
    assert!(matches!(
        svc.store("p", "x", Some(json!([1]))),
        Err(MemoryError::InvalidInput(_))
    ));
    assert!(matches!(
        svc.store("p", "x", Some(json!("s"))),
        Err(MemoryError::InvalidInput(_))
    ));
    Ok(())
}

#[test]
fn store_returns_memory_and_creates_chunks() -> Result<(), TestError> {
    let (_d, mut svc) = service(None)?;
    let m = svc.store("proj", &three_paragraphs(), None)?;
    assert_eq!(m.metadata, json!({}));
    chrono::DateTime::parse_from_rfc3339(&m.created_at)?;
    let hits = svc.search(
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
    svc.store("A", P1, None)?;
    svc.store("B", P1, None)?;
    let hits = svc.search("A", "cola dedicada cobros mensuales", 10, None)?;
    assert_eq!(hits.len(), 1);
    assert!(hits.iter().all(|h| h.memory.project_id == "A"));
    Ok(())
}

#[test]
fn search_filters_metadata() -> Result<(), TestError> {
    let (_d, mut svc) = service(None)?;
    svc.store(
        "p",
        "configuracion de pagos en produccion",
        Some(json!({"env":"prod"})),
    )?;
    let staging = svc.store(
        "p",
        "configuracion de pagos en staging",
        Some(json!({"env":"staging"})),
    )?;
    let filter = json!({"env":"prod"});
    let hits = svc.search("p", "configuracion de pagos", 10, Some(&filter))?;
    assert_eq!(hits.len(), 1);
    assert!(hits.iter().all(|h| h.memory.id != staging.id));
    Ok(())
}

#[test]
fn search_returns_parent_once() -> Result<(), TestError> {
    let (_d, mut svc) = service(None)?;
    let content = format!("{P3}\n\nEl despliegue de la pasarela tambien exige canary releases y rollback automatico en cada region.");
    let m = svc.store("p", &content, None)?;
    let hits = svc.search(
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
    let m = svc.store(
        "p",
        "El fallo ERR_PG_LOCK_9042 aparece al migrar la tabla de pagos.",
        None,
    )?;
    svc.store(
        "p",
        "Otra nota sin relacion alguna sobre colores corporativos.",
        None,
    )?;
    let hits = svc.search("p", "ERR_PG_LOCK_9042", 5, None)?;
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].memory.id, m.id);
    Ok(())
}

#[test]
fn reranker_sees_matching_chunk() -> Result<(), TestError> {
    let (reranker, seen) = ScriptedReranker::new(&[]);
    let (_d, mut svc) = service(Some(Box::new(reranker)))?;
    svc.store("p", &three_paragraphs(), None)?;
    svc.search("p", "canary releases porcentaje inicial rollback", 5, None)?;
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
    svc.store("p", "alpha deploy guide ZEBRA", None)?;
    let b = svc.store("p", "alpha deploy guide YAK", None)?;
    let hits = svc.search("p", "alpha deploy guide", 5, None)?;
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].memory.id, b.id);
    Ok(())
}

#[test]
fn reranker_failure_falls_back() -> Result<(), TestError> {
    let (_d, mut svc) = service(Some(Box::new(FailingReranker)))?;
    let m = svc.store("p", P1, None)?;
    let hits = svc.search("p", "cola dedicada cobros mensuales", 5, None)?;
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
    svc.store_at(
        "p",
        "alpha deploy guide ZEBRA",
        None,
        Utc::now() - Duration::days(90),
    )?;
    let recent = svc.store("p", "alpha deploy guide YAK", None)?;
    let hits = svc.search("p", "alpha deploy guide", 5, None)?;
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
    let old = svc.store_at(
        "p",
        "alpha deploy guide ZEBRA",
        None,
        Utc::now() - Duration::days(90),
    )?;
    svc.store("p", "alpha deploy guide YAK", None)?;
    let hits = svc.search("p", "alpha deploy guide", 5, None)?;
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
    let accepted = svc.store("p", "La cola de pagos usa SQS FIFO.", None)?;
    let discarded = svc.store(
        "p",
        "Para la cola de pagos descartamos usar Kafka por su costo.",
        None,
    )?;
    let hits = svc.search("p", "¿Qué usamos para la cola de pagos?", 5, None)?;
    let ids: Vec<&str> = hits.iter().map(|h| h.memory.id.as_str()).collect();
    assert_eq!(ids, vec![accepted.id.as_str()]);
    // Asking about discarded options still finds them.
    let hits = svc.search("p", "¿Qué descartamos para la cola de pagos?", 5, None)?;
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
    let postmortem = svc.store(
        "p",
        &format!("{MARKER_PARAGRAPH}\n\n{ANSWER_PARAGRAPH}"),
        None,
    )?;
    let hits = svc.search("p", "incidente cola de pagos", 5, None)?;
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
        svc.store("p", &format!("alpha deploy guide numero{i}"), None)?;
    }
    assert_eq!(svc.search("p", "alpha deploy guide", 10, None)?.len(), 10);
    Ok(())
}

#[test]
fn limit_is_clamped() -> Result<(), TestError> {
    let (_d, mut svc) = service(None)?;
    svc.store("p", "alpha deploy guide", None)?;
    assert!(matches!(
        svc.search("p", "alpha", 0, None),
        Err(MemoryError::InvalidInput(_))
    ));
    assert!(svc.search("p", "alpha", 500, None)?.len() <= MAX_LIMIT);
    Ok(())
}

#[test]
fn delete_removes_from_search() -> Result<(), TestError> {
    let (_d, mut svc) = service(None)?;
    let m = svc.store("p", "alpha deploy guide", None)?;
    assert_eq!(svc.search("p", "alpha deploy guide", 5, None)?.len(), 1);
    assert!(svc.delete(&m.id)?);
    assert!(svc.search("p", "alpha deploy guide", 5, None)?.is_empty());
    assert!(!svc.delete("no-such-id")?);
    Ok(())
}

#[test]
fn search_with_fts_syntax_does_not_error() -> Result<(), TestError> {
    let (_d, mut svc) = service(None)?;
    svc.store("p", "foo bar baz", None)?;
    assert!(svc.search("p", "foo\" OR * (bar:", 5, None).is_ok());
    Ok(())
}

use std::collections::HashMap;

pub const RRF_K: f64 = 60.0;

#[derive(Debug, Clone)]
pub struct SearchConfig {
    pub min_cosine: f32,
    pub min_rerank_score: f32,
    pub recency_weight_rerank: f64,
    pub recency_weight_rrf: f64,
    pub recency_half_life_days: f64,
    pub duplicate_threshold: f32,
}

/// Calibrated with `tests/benchmark.rs` (e5-small + jina-reranker-v2 int8):
/// - `min_cosine` only trims the vector candidate list; e5 cosines of unrelated
///   text reach ~0.83, so the re-ranker is what rejects off-topic results.
/// - `min_rerank_score`: relevant answers score >= 0.62, unrelated candidates
///   <= 0.16; 0.30 leaves a clear margin on both sides.
/// - Recency adds at most 0.05 on the re-rank scale: it only reorders near ties.
impl Default for SearchConfig {
    fn default() -> Self {
        Self {
            min_cosine: 0.80,
            min_rerank_score: 0.30,
            recency_weight_rerank: 0.05,
            recency_weight_rrf: 0.002,
            recency_half_life_days: 30.0,
            // Calibrado con tests/duplicates.rs (e5-small int8, producto punto):
            // Stored: Postgres->Redis 0.8938, SQS->Kafka 0.9024, deploy prod->staging 0.9044
            // Duplicate: Postgres 15->16 0.9821, webhook Stripe 0.9769, cargo test 0.9739
            // 0.94 deja ~0.034 de margen por ambos lados.
            // Sonda de 78 pares sobre 13 memorias en el estilo real del usuario: ningun par >= 0.94;
            // el maximo fue 0.9297 entre dos memorias `command` distintas con la misma plantilla,
            // asi que el margen para `command` de misma plantilla es ~0.01: vigilar falsos positivos.
            duplicate_threshold: 0.94,
        }
    }
}

/// Reciprocal Rank Fusion over ranked lists of chunk ids (best first).
/// Returns `(id, score)` sorted by score descending; ties keep first-seen order.
pub fn rrf_fuse(rankings: &[&[i64]]) -> Vec<(i64, f64)> {
    let mut order: Vec<i64> = Vec::new();
    let mut scores: HashMap<i64, f64> = HashMap::new();
    for ranking in rankings {
        for (rank, id) in ranking.iter().enumerate() {
            let entry = scores.entry(*id).or_insert_with(|| {
                order.push(*id);
                0.0
            });
            *entry += 1.0 / (RRF_K + rank as f64 + 1.0);
        }
    }
    let mut fused: Vec<(i64, f64)> = order.into_iter().map(|id| (id, scores[&id])).collect();
    fused.sort_by(|a, b| b.1.total_cmp(&a.1));
    fused
}

/// `0.5^(age / half_life)`; 1.0 for non-positive age.
pub fn recency_decay(age_days: f64, half_life_days: f64) -> f64 {
    if age_days <= 0.0 || half_life_days <= 0.0 {
        return 1.0;
    }
    0.5_f64.powf(age_days / half_life_days)
}

const NEGATION_MARKERS: &[&str] = &[
    "descartamos",
    "descartado",
    "descartada",
    "se descartó",
    "rechazamos",
    "se rechazó",
    "no usaremos",
    "no se usará",
    "no se usarán",
];

fn has_negation_marker(text: &str) -> bool {
    let lower = text.to_lowercase();
    NEGATION_MARKERS.iter().any(|marker| lower.contains(marker))
}

/// A discarded or rejected decision that the query is not asking about.
/// Embeddings and the re-ranker both score "we discarded X for the payments
/// queue" as a strong answer to "what do we use for the payments queue?", so
/// search drops these candidates unless the query itself mentions discarding.
pub fn is_discarded_decision(query: &str, text: &str) -> bool {
    !has_negation_marker(query) && has_negation_marker(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discarded_decision_detection() {
        let discarded = "Propuesta descartada: descartamos usar Kafka. No se usarán.";
        assert!(is_discarded_decision("¿Qué cola usamos?", discarded));
        assert!(is_discarded_decision("cola", "SE DESCARTÓ RabbitMQ"));
        assert!(!is_discarded_decision("¿Qué descartamos?", discarded));
        assert!(!is_discarded_decision(
            "¿Qué cola usamos?",
            "Usamos SQS FIFO."
        ));
    }

    #[test]
    fn plain_negatives_are_not_discarded_decisions() {
        assert!(!is_discarded_decision(
            "¿usamos ORM?",
            "No usamos ORM, usamos SQL a mano."
        ));
        assert!(!is_discarded_decision(
            "error de red",
            "Error: conexión rechazada por el servidor"
        ));
    }

    #[test]
    fn rrf_rewards_presence_in_both_lists() {
        let fused = rrf_fuse(&[&[1, 2, 3], &[3, 4]]);
        assert_eq!(fused[0].0, 3);
        assert_eq!(fused.len(), 4);
        assert!(fused.windows(2).all(|w| w[0].1 >= w[1].1));
    }

    #[test]
    fn rrf_single_list_keeps_order() {
        let ids: Vec<i64> = rrf_fuse(&[&[7, 5, 9]])
            .into_iter()
            .map(|(i, _)| i)
            .collect();
        assert_eq!(ids, vec![7, 5, 9]);
    }

    #[test]
    fn decay_halves_each_half_life() {
        assert!((recency_decay(30.0, 30.0) - 0.5).abs() < 1e-12);
        assert!((recency_decay(60.0, 30.0) - 0.25).abs() < 1e-12);
        assert_eq!(recency_decay(0.0, 30.0), 1.0);
        assert_eq!(recency_decay(-5.0, 30.0), 1.0);
    }
}

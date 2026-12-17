use std::collections::HashMap;

pub const RRF_K: f64 = 60.0;

#[derive(Debug, Clone)]
pub struct SearchConfig {
    pub min_cosine: f32,
    pub min_rerank_score: f32,
    pub recency_weight_rerank: f64,
    pub recency_weight_rrf: f64,
    pub recency_half_life_days: f64,
}

impl Default for SearchConfig {
    fn default() -> Self {
        Self {
            min_cosine: 0.80,
            min_rerank_score: 0.20,
            recency_weight_rerank: 0.05,
            recency_weight_rrf: 0.002,
            recency_half_life_days: 30.0,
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

#[cfg(test)]
mod tests {
    use super::*;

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

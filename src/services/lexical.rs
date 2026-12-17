pub fn clean_lexical_query(query: &str) -> String {
    const STOPWORDS: &[&str] = &[
        "como", "cómo", "cual", "cuál", "cuales", "cuáles", "cuanto", "cuánto", "cuantos",
        "cuántos", "cuanta", "cuánta", "cuantas", "cuántas", "donde", "dónde", "quien", "quién",
        "quienes", "quiénes", "que", "qué", "cada", "para", "por", "con", "sin", "sobre", "entre",
        "hacia", "desde", "del", "las", "los", "una", "uno", "unos", "unas",
    ];
    let cleaned: Vec<&str> = query
        .split(|c: char| !c.is_alphanumeric() && c != '_' && c != '-')
        .filter(|word| {
            let lower = word.to_lowercase();
            !lower.is_empty() && !STOPWORDS.contains(&lower.as_str())
        })
        .collect();
    if cleaned.is_empty() {
        query.to_string()
    } else {
        cleaned.join(" ")
    }
}

/// Builds a safe FTS5 MATCH expression: every term quoted (inner quotes
/// doubled) and joined with OR. `None` when no term has alphanumerics.
pub fn fts_match_expression(cleaned_query: &str) -> Option<String> {
    let terms: Vec<String> = cleaned_query
        .split_whitespace()
        .filter(|t| t.chars().any(|c| c.is_alphanumeric()))
        .map(|t| format!("\"{}\"", t.replace('"', "\"\"")))
        .collect();
    if terms.is_empty() {
        None
    } else {
        Some(terms.join(" OR "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removes_spanish_stopwords() {
        let cleaned = clean_lexical_query("¿Cuál es el límite del webhook?");
        assert!(!cleaned.to_lowercase().contains("cuál"));
        assert!(!cleaned.split(' ').any(|w| w == "del"));
        assert!(cleaned.contains("webhook"));
    }

    #[test]
    fn keeps_error_codes() {
        assert_eq!(clean_lexical_query("ERR_PG_LOCK_9042"), "ERR_PG_LOCK_9042");
    }

    #[test]
    fn all_stopwords_falls_back_to_input() {
        assert_eq!(clean_lexical_query("¿Qué cómo?"), "¿Qué cómo?");
    }

    #[test]
    fn fts_query_escapes_operators() {
        let expr = fts_match_expression("foo\" OR * (bar:").unwrap_or_default();
        assert_eq!(expr, "\"foo\"\"\" OR \"OR\" OR \"(bar:\"");
        let mut in_quotes = false;
        for c in expr.chars() {
            if c == '"' {
                in_quotes = !in_quotes;
            } else if !in_quotes && matches!(c, '*' | '(' | ':') {
                panic!("operator outside quotes: {expr}");
            }
        }
    }

    #[test]
    fn fts_joins_terms_with_or() {
        assert_eq!(
            fts_match_expression("cola pagos"),
            Some("\"cola\" OR \"pagos\"".to_string())
        );
    }

    #[test]
    fn fts_empty_or_symbols_is_none() {
        assert_eq!(fts_match_expression(""), None);
        assert_eq!(fts_match_expression("* ( ) :"), None);
    }
}

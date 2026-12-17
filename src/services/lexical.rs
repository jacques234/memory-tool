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
}

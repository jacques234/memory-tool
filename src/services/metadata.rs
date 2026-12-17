use serde_json::Value;

/// True if `haystack` contains `needle`: objects are matched recursively
/// (every needle key must exist and match); arrays and scalars by equality.
pub fn json_contains(haystack: &Value, needle: &Value) -> bool {
    match (haystack, needle) {
        (Value::Object(h), Value::Object(n)) => n
            .iter()
            .all(|(k, nv)| h.get(k).is_some_and(|hv| json_contains(hv, nv))),
        _ => haystack == needle,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn matches_subset_of_keys() {
        let h = json!({"env":"prod","topic":"x"});
        assert!(json_contains(&h, &json!({"env":"prod"})));
        assert!(!json_contains(&h, &json!({"env":"staging"})));
        assert!(json_contains(&h, &json!({})));
    }

    #[test]
    fn matches_nested() {
        assert!(json_contains(
            &json!({"a":{"b":1,"c":2}}),
            &json!({"a":{"b":1}})
        ));
    }

    #[test]
    fn arrays_and_scalars_by_equality() {
        let h = json!({"tags":["a","b"]});
        assert!(json_contains(&h, &json!({"tags":["a","b"]})));
        assert!(!json_contains(&h, &json!({"tags":["a"]})));
    }

    #[test]
    fn missing_key_is_false() {
        assert!(!json_contains(&json!({"a":1}), &json!({"b":1})));
    }
}

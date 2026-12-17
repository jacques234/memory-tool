const MAX_CHUNK_CHARS: usize = 400;
const MIN_PARAGRAPH_CHARS: usize = 80;

fn char_len(s: &str) -> usize {
    s.chars().count()
}

/// Breaks a piece longer than the limit at the last space before it (or hard
/// at the limit when there is none). Pieces within the limit pass unchanged.
fn split_oversized(piece: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = piece;
    while char_len(rest) > MAX_CHUNK_CHARS {
        let cut_byte = rest
            .char_indices()
            .nth(MAX_CHUNK_CHARS)
            .map_or(rest.len(), |(i, _)| i);
        let split = rest[..cut_byte]
            .rfind(' ')
            .filter(|&i| i > 0)
            .map_or(cut_byte, |i| i + 1);
        out.push(rest[..split].to_string());
        rest = &rest[split..];
    }
    if !rest.is_empty() {
        out.push(rest.to_string());
    }
    out
}

/// Splits `content` into chunks of at most 400 characters. Non-empty input
/// always yields at least one chunk.
pub fn split_into_chunks(content: &str) -> Vec<String> {
    let normalized = content.replace("\r\n", "\n");
    let raw_paragraphs: Vec<&str> = if normalized.contains("\n\n") {
        normalized.split("\n\n").collect()
    } else if char_len(&normalized) > 300 && normalized.contains('\n') {
        normalized.lines().collect()
    } else {
        vec![normalized.as_str()]
    };

    let mut merged: Vec<String> = Vec::new();
    for p in raw_paragraphs {
        let trimmed = p.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(last) = merged.last_mut() {
            if char_len(last) < MIN_PARAGRAPH_CHARS {
                last.push_str("\n\n");
                last.push_str(trimmed);
                continue;
            }
        }
        merged.push(trimmed.to_string());
    }

    if merged.len() >= 2
        && merged
            .last()
            .is_some_and(|l| char_len(l) < MIN_PARAGRAPH_CHARS)
    {
        let last = merged.pop().unwrap_or_default();
        if let Some(prev) = merged.last_mut() {
            prev.push_str("\n\n");
            prev.push_str(&last);
        }
    }

    let mut chunks = Vec::new();
    for paragraph in merged {
        let trimmed = paragraph.trim();
        if char_len(trimmed) <= MAX_CHUNK_CHARS {
            chunks.push(trimmed.to_string());
            continue;
        }
        let mut current = String::new();
        for sentence in trimmed.split_inclusive(". ").flat_map(split_oversized) {
            if !current.is_empty() && char_len(&current) + char_len(&sentence) > MAX_CHUNK_CHARS {
                chunks.push(current.trim().to_string());
                current.clear();
            }
            current.push_str(&sentence);
        }
        if !current.trim().is_empty() {
            chunks.push(current.trim().to_string());
        }
    }
    chunks
}

#[cfg(test)]
mod tests {
    use super::*;

    fn long_para(seed: &str, len: usize) -> String {
        let mut s = String::new();
        while char_len(&s) < len {
            s.push_str(seed);
        }
        s.chars().take(len).collect()
    }

    #[test]
    fn short_text_is_single_chunk() {
        assert_eq!(split_into_chunks("Usamos SQS."), vec!["Usamos SQS."]);
    }

    #[test]
    fn paragraphs_become_chunks() {
        let a = long_para("alfa beta gamma ", 100);
        let b = long_para("delta epsilon ", 100);
        let chunks = split_into_chunks(&format!("{a}\n\n{b}"));
        assert_eq!(chunks.len(), 2);
    }

    #[test]
    fn short_trailing_paragraph_is_merged() {
        let a = long_para("alfa beta gamma ", 100);
        let b = long_para("delta epsilon ", 100);
        let chunks = split_into_chunks(&format!("{a}\n\n{b}\n\ncorto"));
        assert_eq!(chunks.len(), 2);
        assert!(chunks[1].ends_with("corto"));
    }

    #[test]
    fn long_paragraph_split_by_sentences() {
        let text = long_para("Esta es una frase de prueba. ", 900);
        let chunks = split_into_chunks(&text);
        assert!(chunks.len() >= 3);
        assert!(chunks.iter().all(|c| char_len(c) <= 400));
    }

    #[test]
    fn splits_long_text_without_periods() {
        let text = long_para("palabra otra ñandú ", 3000);
        let chunks = split_into_chunks(&text);
        assert!(chunks.len() >= 8);
        assert!(chunks.iter().all(|c| !c.is_empty() && char_len(c) <= 400));
        let joined: String = chunks.concat().split_whitespace().collect();
        let original: String = text.split_whitespace().collect();
        assert_eq!(joined, original);
    }

    #[test]
    fn splits_unbroken_text_hard() {
        let text = "x".repeat(1000);
        let chunks = split_into_chunks(&text);
        assert!(chunks.iter().all(|c| char_len(c) <= 400));
        assert_eq!(chunks.concat(), text);
    }

    #[test]
    fn crlf_is_normalized() {
        let a = long_para("alfa beta gamma ", 100);
        let b = long_para("delta epsilon ", 100);
        assert_eq!(
            split_into_chunks(&format!("{a}\r\n\r\n{b}")),
            split_into_chunks(&format!("{a}\n\n{b}"))
        );
    }
}

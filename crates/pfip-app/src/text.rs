//! Portuguese text normalization helpers for accent-insensitive search (`search_text`).

/// Normalizes text for Portuguese full-text search:
/// lowercases, strips Portuguese/Latin diacritics (including combining marks),
/// and collapses whitespace into single ASCII spaces.
pub fn normalize_pt_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut last_was_space = true;

    for ch in input.to_lowercase().chars() {
        // Skip Unicode combining diacritical marks (handles NFD-decomposed input).
        if ('\u{0300}'..='\u{036f}').contains(&ch) {
            continue;
        }
        let mapped = match ch {
            'á' | 'à' | 'â' | 'ã' | 'ä' | 'å' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            'ñ' => 'n',
            'ý' | 'ÿ' => 'y',
            other => other,
        };
        if mapped.is_whitespace() {
            if !last_was_space {
                out.push(' ');
                last_was_space = true;
            }
        } else {
            out.push(mapped);
            last_was_space = false;
        }
    }

    if out.ends_with(' ') {
        out.pop();
    }
    out
}

/// Extracts a concise snippet around the first occurrence of any query term in `text`.
pub fn build_search_snippet(text: &str, normalized_terms: &[String], max_chars: usize) -> String {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }

    // Locate match index on normalized copy and approximate corresponding char offset.
    let norm = normalize_pt_text(trimmed);
    let match_char_idx = normalized_terms
        .iter()
        .filter(|t| !t.is_empty())
        .filter_map(|t| {
            norm.find(t.as_str())
                .map(|byte_idx| norm[..byte_idx].chars().count())
        })
        .min()
        .unwrap_or(0);

    let chars: Vec<char> = trimmed.chars().collect();
    let total = chars.len();
    let half = max_chars / 2;
    let start = match_char_idx
        .saturating_sub(half)
        .min(total.saturating_sub(max_chars));
    let end = (start + max_chars).min(total);

    let mut snippet = String::new();
    if start > 0 {
        snippet.push('…');
    }
    snippet.extend(&chars[start..end]);
    if end < total {
        snippet.push('…');
    }
    snippet
}

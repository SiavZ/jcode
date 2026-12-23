// Purpose: Tokenize session search text, score matches, filter paths and dates and extract snippets around matching terms.
// Invariants: Preserve split-then-lowercase query semantics, reject invalid UTF-8 on the Unicode path and align snippet cuts to character boundaries.
// Outbound module/file tree:
// crates/jcode-session-types/src/search.rs
// ├── external: chrono [runtime]
// ├── external: memchr [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-session-types/src/search.rs
// ├── crates/jcode-app-core/src/tool/session_search.rs
// ├── crates/jcode-app-core/src/tool/session_search/execution.rs
// ├── crates/jcode-app-core/src/tool/session_search_filters.rs
// ├── crates/jcode-app-core/src/tool/session_search_index.rs
// ├── crates/jcode-app-core/src/tool/session_search_index_normalization_tests.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-session-types/src/prelowercased_tokenization_probe.rs
// ├── crates/jcode-session-types/src/prelowercased_tokenization_tests.rs
// ├── crates/jcode-session-types/src/session_search_tests.rs
// ├── crates/jcode-session-types/tests/search_traversals.rs
// └── crates/jcode-session-types/tests/search_traversals/legacy.rs
use std::collections::HashSet;

#[derive(Debug, Clone)]
pub struct SessionSearchQueryProfile {
    pub normalized: String,
    pub terms: Vec<String>,
    pub min_term_matches: usize,
}

impl SessionSearchQueryProfile {
    pub fn new(query: &str) -> Self {
        let normalized = query.trim().to_lowercase();
        let terms = tokenize_session_search_query(&normalized);
        let min_term_matches = minimum_session_search_term_matches(terms.len());
        Self {
            normalized,
            terms,
            min_term_matches,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.normalized.is_empty()
    }

    pub fn is_actionable(&self) -> bool {
        !self.normalized.is_empty() && !self.terms.is_empty()
    }
}

#[derive(Debug, Clone)]
pub struct SessionSearchMatchScore {
    pub snippet: String,
    pub score: f64,
    pub matched_terms: Vec<String>,
    pub exact_match: bool,
}

pub fn score_session_search_text_match(
    text: &str,
    query: &SessionSearchQueryProfile,
) -> Option<SessionSearchMatchScore> {
    if !query.is_actionable() {
        return None;
    }

    let text_lower = text.to_lowercase();
    let exact_pos = (!query.normalized.is_empty())
        .then(|| text_lower.find(&query.normalized))
        .flatten();

    let mut matched_terms = Vec::new();
    let mut total_term_hits = 0usize;
    let mut first_term_pos = None;

    for term in &query.terms {
        if let Some(pos) = text_lower.find(term) {
            matched_terms.push(term.clone());
            total_term_hits += text_lower.matches(term).count();
            first_term_pos = Some(first_term_pos.map_or(pos, |current: usize| current.min(pos)));
        }
    }

    if exact_pos.is_none() && matched_terms.len() < query.min_term_matches {
        return None;
    }

    let anchor = exact_pos.or(first_term_pos);
    let snippet = extract_session_search_snippet(text, anchor, query, 280);
    let coverage = matched_terms.len() as f64 / query.terms.len() as f64;
    let score = if exact_pos.is_some() { 4.0 } else { 0.0 }
        + coverage * 3.0
        + matched_terms.len() as f64 * 0.25
        + (total_term_hits as f64 / (text.len() as f64 + 1.0)) * 200.0;

    Some(SessionSearchMatchScore {
        snippet,
        score,
        matched_terms,
        exact_match: exact_pos.is_some(),
    })
}

pub fn session_search_raw_matches_query(raw: &[u8], query: &SessionSearchQueryProfile) -> bool {
    if !query.is_actionable() {
        return false;
    }

    if query.normalized.is_ascii() {
        if contains_case_insensitive_bytes(raw, query.normalized.as_bytes()) {
            return true;
        }
        // Public profiles may request zero hits. Avoid underflow, and stop once
        // enough terms match without changing duplicate or empty-term semantics.
        return query.min_term_matches == 0
            || query
                .terms
                .iter()
                .filter(|term| contains_case_insensitive_bytes(raw, term.as_bytes()))
                .nth(query.min_term_matches - 1)
                .is_some();
    }

    let Ok(raw_text) = std::str::from_utf8(raw) else {
        return false;
    };
    normalized_session_search_text_matches(&raw_text.to_lowercase(), query)
}

pub fn session_search_path_matches_query(
    path_text: &str,
    query: &SessionSearchQueryProfile,
) -> bool {
    normalized_session_search_text_matches(&path_text.to_lowercase(), query)
}

pub fn normalized_session_search_text_matches(
    text_lower: &str,
    query: &SessionSearchQueryProfile,
) -> bool {
    if !query.is_actionable() {
        return false;
    }
    if text_lower.contains(&query.normalized) {
        return true;
    }
    query
        .terms
        .iter()
        .filter(|term| text_lower.contains(term.as_str()))
        .count()
        >= query.min_term_matches
}

pub fn tokenize_session_search_query(query: &str) -> Vec<String> {
    let mut terms = Vec::new();
    let mut seen = HashSet::new();

    for token in query.split(|c: char| !c.is_alphanumeric()) {
        if token.is_empty() {
            continue;
        }

        let token = token.to_lowercase();
        if is_session_search_stop_word(&token) {
            continue;
        }

        let keep = token.chars().count() >= 2 || token.chars().all(|c| c.is_ascii_digit());
        if keep && seen.insert(token.clone()) {
            terms.push(token);
        }
    }

    terms
}

/// Tokenize text already lowercased as a whole, preserving index Unicode boundaries.
/// Ordinary queries intentionally retain split-then-lowercase behavior.
pub fn tokenize_prelowercased_session_search_text(text: &str) -> Vec<String> {
    let mut terms = Vec::new();
    let mut seen: HashSet<&str> = HashSet::new();
    for token in text.split(|c: char| !c.is_alphanumeric()) {
        if token.is_empty() || is_session_search_stop_word(token) {
            continue;
        }
        let keep = token.chars().count() >= 2 || token.chars().all(|c| c.is_ascii_digit());
        if keep && seen.insert(token) {
            terms.push(token.to_owned());
        }
    }
    terms
}

pub fn is_session_search_stop_word(token: &str) -> bool {
    matches!(
        token,
        "a" | "an"
            | "and"
            | "are"
            | "as"
            | "at"
            | "be"
            | "but"
            | "by"
            | "for"
            | "from"
            | "how"
            | "i"
            | "in"
            | "into"
            | "is"
            | "it"
            | "my"
            | "of"
            | "on"
            | "or"
            | "our"
            | "that"
            | "the"
            | "their"
            | "this"
            | "to"
            | "we"
            | "what"
            | "when"
            | "where"
            | "which"
            | "with"
            | "you"
            | "your"
    )
}

pub fn minimum_session_search_term_matches(term_count: usize) -> usize {
    match term_count {
        0 => 0,
        1 => 1,
        2 => 2,
        3..=5 => 2,
        _ => 3,
    }
}

/// Fast case-insensitive byte search. Avoids allocating a lowercase copy of the
/// entire file for the common ASCII-query case.
///
/// Uses memchr's SIMD-accelerated scan to find candidate positions for the
/// first needle byte (both cases when it is an ASCII letter), then verifies the
/// remainder case-insensitively. This is orders of magnitude faster than a
/// naive byte-by-byte scan over multi-megabyte session files.
pub fn contains_case_insensitive_bytes(haystack: &[u8], needle_lower: &[u8]) -> bool {
    let Some((&first_lower, rest)) = needle_lower.split_first() else {
        return true;
    };
    if haystack.len() < needle_lower.len() {
        return false;
    }

    let search_end = haystack.len() - needle_lower.len();
    let first_upper = first_lower.to_ascii_uppercase();
    let mut offset = 0;
    while offset <= search_end {
        let window = &haystack[offset..];
        let found = if first_upper == first_lower {
            memchr::memchr(first_lower, window)
        } else {
            memchr::memchr2(first_lower, first_upper, window)
        };
        let Some(pos) = found else {
            return false;
        };
        let candidate = offset + pos;
        if candidate > search_end {
            return false;
        }
        if haystack[candidate + 1..candidate + needle_lower.len()]
            .iter()
            .zip(rest)
            .all(|(&hb, &nb)| hb.to_ascii_lowercase() == nb)
        {
            return true;
        }
        offset = candidate + 1;
    }
    false
}

pub fn session_search_working_dir_matches(session_wd: &str, filter: &str) -> bool {
    let session_norm = normalize_path_for_session_search_match(session_wd);
    let filter_norm = normalize_path_for_session_search_match(filter);
    if filter_norm.is_empty() {
        return true;
    }

    if session_norm == filter_norm {
        return true;
    }

    let filter_with_sep = format!("{filter_norm}/");
    if session_norm.starts_with(&filter_with_sep) {
        return true;
    }

    // If the user supplied only a project name or path fragment, keep substring
    // matching as a fallback. This preserves the previous loose behavior while
    // making absolute path filters deterministic above.
    !filter_norm.contains('/') && session_norm.contains(&filter_norm)
}

pub fn session_search_field_filter_matches(value: Option<&str>, filter: Option<&str>) -> bool {
    let Some(filter) = filter else {
        return true;
    };
    value
        .map(|value| value.to_ascii_lowercase().contains(filter))
        .unwrap_or(false)
}

pub fn session_search_datetime_matches(
    value: chrono::DateTime<chrono::Utc>,
    after: Option<chrono::DateTime<chrono::Utc>>,
    before: Option<chrono::DateTime<chrono::Utc>>,
) -> bool {
    if after.is_some_and(|after| value < after) {
        return false;
    }
    if before.is_some_and(|before| value > before) {
        return false;
    }
    true
}

pub fn normalize_path_for_session_search_match(path: &str) -> String {
    path.trim()
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_lowercase()
}

/// Extract a snippet around the first match.
pub fn extract_session_search_snippet(
    text: &str,
    anchor: Option<usize>,
    query: &SessionSearchQueryProfile,
    max_len: usize,
) -> String {
    if let Some(pos) = anchor {
        let focus_len = if !query.normalized.is_empty() {
            query.normalized.len()
        } else {
            query.terms.first().map(|term| term.len()).unwrap_or(0)
        };
        let start = pos.saturating_sub(max_len / 2);
        let end = (pos + focus_len + max_len / 2).min(text.len());

        let start = floor_char_boundary(text, start);
        let end = ceil_char_boundary(text, end);

        let start = text[..start]
            .rfind(char::is_whitespace)
            .map(|p| p + 1)
            .unwrap_or(start);
        let end = text[end..]
            .find(char::is_whitespace)
            .map(|p| end + p)
            .unwrap_or(end);

        let mut snippet = text[start..end].to_string();
        if start > 0 {
            snippet = format!("...{}", snippet);
        }
        if end < text.len() {
            snippet = format!("{}...", snippet);
        }
        snippet
    } else {
        text.chars().take(max_len).collect()
    }
}

fn floor_char_boundary(s: &str, i: usize) -> usize {
    if i >= s.len() {
        return s.len();
    }
    let mut idx = i;
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

fn ceil_char_boundary(s: &str, i: usize) -> usize {
    if i >= s.len() {
        return s.len();
    }
    let mut idx = i;
    while idx < s.len() && !s.is_char_boundary(idx) {
        idx += 1;
    }
    idx.min(s.len())
}

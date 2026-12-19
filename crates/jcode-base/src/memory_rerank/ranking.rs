// Purpose: Format bounded one-based candidate lists and decode model rankings into unique indices.
// Invariants: Keep the query tail and candidate heads and distinguish missing rankings from an explicit empty array.
// Outbound module/file tree:
// crates/jcode-base/src/memory_rerank/ranking.rs
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/memory_rerank/ranking.rs
// ├── crates/jcode-base/src/memory_rerank.rs
// └── crates/jcode-base/src/memory_rerank/tests.rs
use std::collections::HashSet;

/// Cap the query length fed to the reranker. The query should already be the
/// focused (noise-stripped) view; this is a defensive bound. We keep the TAIL,
/// which carries the most recent intent.
const MAX_QUERY_CHARS: usize = 4000;

/// Per-candidate content cap so a single huge memory cannot dominate the prompt.
const MAX_CANDIDATE_CHARS: usize = 600;

fn truncate_tail(s: &str, max: usize) -> String {
    let count = s.chars().count();
    if count <= max {
        return s.to_string();
    }
    s.chars().skip(count - max).collect()
}

fn truncate_head(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    s.chars().take(max).collect()
}

/// Build the listwise rerank prompt from a focused query and `(id, content)`
/// candidate pairs. Candidates are presented as a 1-based numbered list.
pub fn build_rerank_prompt(focused_query: &str, candidates: &[(String, String)]) -> String {
    build_rerank_prompt_from_contents(
        focused_query,
        candidates.iter().map(|(_, content)| content.as_str()),
    )
}

// Consume borrowed contents synchronously, returning only the bounded owned prompt.
// No candidate copies or input iterator need to survive an inference await.
pub(super) fn build_rerank_prompt_from_contents<'a>(
    focused_query: &str,
    contents: impl ExactSizeIterator<Item = &'a str>,
) -> String {
    let q = truncate_tail(focused_query, MAX_QUERY_CHARS);
    let mut p = String::with_capacity(256 + contents.len() * 64);
    p.push_str("CURRENT REQUEST:\n");
    p.push_str(&q);
    p.push_str("\n\nCANDIDATE MEMORIES:\n");
    for (i, content) in contents.enumerate() {
        let one_line = truncate_head(content, MAX_CANDIDATE_CHARS).replace('\n', " ");
        p.push_str(&format!("{}. {}\n", i + 1, one_line));
    }
    p.push_str("\nReturn candidate numbers ranked best-first as a JSON array.");
    p
}

/// Parse a ranked JSON array of 1-based candidate numbers into 0-based indices,
/// preserving order and dropping out-of-range / duplicate entries. Tolerates
/// surrounding prose by extracting the first `[`..`]` span.
///
/// Returns `None` when NO JSON array is found (unparseable / garbage response),
/// which the caller must treat as a *failure* (fall back to hybrid order), vs
/// `Some(vec![])` for a genuine empty array `[]` (model judged nothing relevant,
/// which the caller honors). These two cases have opposite correct behavior.
pub fn extract_ranking(resp: &str, n: usize) -> Option<Vec<usize>> {
    let (s, e) = (resp.find('[')?, resp.rfind(']')?);
    if e < s {
        return None;
    }
    let nums: Vec<i64> = serde_json::from_str(&resp[s..=e]).ok()?;
    let mut seen = HashSet::new();
    Some(
        nums.into_iter()
            .filter_map(|x| {
                let idx = usize::try_from(x).ok()?;
                if idx >= 1 && idx <= n && seen.insert(idx) {
                    Some(idx - 1)
                } else {
                    None
                }
            })
            .collect(),
    )
}

/// Backwards-compatible wrapper: parse a ranking, treating "no array found" the
/// same as "empty array" (both yield an empty Vec). Used by the offline
/// benchmark where the failure/empty distinction is not needed. Production uses
/// [`extract_ranking`] to distinguish the two.
pub fn parse_rerank_response(resp: &str, n: usize) -> Vec<usize> {
    extract_ranking(resp, n).unwrap_or_default()
}

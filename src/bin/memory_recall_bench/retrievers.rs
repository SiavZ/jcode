// Purpose: Rank memories with dense, BM25 and fused retrieval, and apply the injection gate.
// Invariants: Dense retrieval mirrors the production threshold and gap filter.
// Outbound module/file tree:
// src/bin/memory_recall_bench/retrievers.rs
// ├── crates/jcode-base/src/embedding.rs
// ├── external: std [runtime]
// └── src/bin/memory_recall_bench/corpus.rs
use super::corpus::{Corpus, CorpusMemory};
use jcode::embedding;
use std::collections::{HashMap, HashSet};

// ---- Tunables that mirror production retrieval (memory.rs) ----
pub(super) const EMBEDDING_SIMILARITY_THRESHOLD: f32 = 0.5;
pub(super) const EMBEDDING_MAX_HITS: usize = 10;
const GAP_FACTOR: f32 = 0.25;
const MIN_KEEP: usize = 1;
// Memory agent context window (memory_prompt.rs constants are private; the
// production path calls format_context_for_relevance over the full message list).

// ---------------- Retrievers ----------------

/// Faithful re-implementation of MemoryManager::score_and_filter for the dense
/// (embedding) path, including the score-distribution gap filter.
pub(super) fn dense_retrieve(
    query_emb: &[f32],
    corpus: &Corpus,
    threshold: f32,
    limit: usize,
    apply_gap: bool,
) -> Vec<(String, f32)> {
    let entries: Vec<&CorpusMemory> = corpus.active().filter(|m| m.embedding.is_some()).collect();
    let emb_refs: Vec<&[f32]> = entries
        .iter()
        .filter_map(|m| m.embedding.as_deref())
        .collect();
    let scores = embedding::batch_cosine_similarity(query_emb, &emb_refs);

    let mut scored: Vec<(String, f32)> = entries
        .iter()
        .zip(scores)
        .filter(|(_, s)| *s >= threshold)
        .map(|(m, s)| (m.id.clone(), s))
        .collect();
    scored.sort_by(|a, b| b.1.total_cmp(&a.1));
    scored.truncate(limit);

    if apply_gap {
        scored = apply_gap_filter(scored, threshold);
    }
    scored
}

fn apply_gap_filter(scored: Vec<(String, f32)>, threshold: f32) -> Vec<(String, f32)> {
    if scored.len() <= 1 {
        return scored;
    }
    let top = scored[0].1;
    let range = (top - threshold).max(0.01);
    let max_gap = range * GAP_FACTOR;
    let mut keep = scored.len();
    for i in 1..scored.len() {
        let drop = scored[i - 1].1 - scored[i].1;
        if drop > max_gap && i >= MIN_KEEP {
            keep = i;
            break;
        }
    }
    scored.into_iter().take(keep).collect()
}

/// Simple BM25 lexical retriever over memory content (for hybrid experiments
/// and to widen the candidate pool so pooled gold labels are less biased).
pub(super) struct Bm25 {
    docs: Vec<(String, Vec<String>)>, // (id, tokens)
    df: HashMap<String, usize>,
    avgdl: f32,
    n: usize,
}

impl Bm25 {
    pub(super) fn build(corpus: &Corpus) -> Bm25 {
        let mut docs = Vec::new();
        let mut df: HashMap<String, usize> = HashMap::new();
        let mut total_len = 0usize;
        for m in corpus.active() {
            let toks = tokenize(&m.content);
            total_len += toks.len();
            let unique: HashSet<&String> = toks.iter().collect();
            for t in unique {
                *df.entry(t.clone()).or_insert(0) += 1;
            }
            docs.push((m.id.clone(), toks));
        }
        let n = docs.len().max(1);
        Bm25 {
            avgdl: total_len as f32 / n as f32,
            n,
            docs,
            df,
        }
    }

    pub(super) fn search(&self, query: &str, limit: usize) -> Vec<(String, f32)> {
        const K1: f32 = 1.2;
        const B: f32 = 0.75;
        let q = tokenize(query);
        let qset: HashSet<&String> = q.iter().collect();
        let mut out: Vec<(String, f32)> = Vec::new();
        for (id, toks) in &self.docs {
            let dl = toks.len() as f32;
            let mut tf: HashMap<&String, f32> = HashMap::new();
            for t in toks {
                *tf.entry(t).or_insert(0.0) += 1.0;
            }
            let mut score = 0.0f32;
            for term in &qset {
                let Some(&f) = tf.get(*term) else { continue };
                let n_q = *self.df.get(*term).unwrap_or(&0) as f32;
                if n_q == 0.0 {
                    continue;
                }
                let idf = (((self.n as f32 - n_q + 0.5) / (n_q + 0.5)) + 1.0).ln();
                let denom = f + K1 * (1.0 - B + B * dl / self.avgdl);
                score += idf * (f * (K1 + 1.0)) / denom;
            }
            if score > 0.0 {
                out.push((id.clone(), score));
            }
        }
        out.sort_by(|a, b| b.1.total_cmp(&a.1));
        out.truncate(limit);
        out
    }
}

fn tokenize(s: &str) -> Vec<String> {
    s.split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|t| !t.is_empty())
        .map(|t| t.to_lowercase())
        .collect()
}

/// Gentle importance prior from confidence/strength/recency. Multiplicative
/// tiebreaker on the fused relevance score; never dominates relevance.
pub(super) fn memory_prior(m: &CorpusMemory) -> f32 {
    let conf = 0.9 + 0.2 * m.confidence.clamp(0.0, 1.0);
    let strength = 1.0 + 0.05 * (m.strength as f32 + 1.0).ln().min(3.0);
    let recency = 1.0 + 0.1 * (-(m.age_days.max(0.0)) / 120.0).exp();
    conf * strength * recency
}

/// Build a focused query from the raw context window: drop system-reminder
/// blocks and tool-call markers, keep human/assistant prose, and over-weight the
/// most recent user message (the strongest signal of current intent) by
/// repeating it. Mirrors what a production recall-3 query builder would do.
pub(super) fn focus_query(raw: &str) -> String {
    let mut kept: Vec<String> = Vec::new();
    let mut last_user: Option<String> = None;
    let mut in_reminder = false;
    let mut current_role = "";

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("<system-reminder>") {
            in_reminder = true;
            continue;
        }
        if trimmed.ends_with("</system-reminder>") {
            in_reminder = false;
            continue;
        }
        if in_reminder {
            continue;
        }
        if trimmed == "User:" {
            current_role = "user";
            continue;
        }
        if trimmed == "Assistant:" {
            current_role = "assistant";
            continue;
        }
        // Drop tool markers and result dumps (noise for intent).
        if trimmed.starts_with("[Tool:")
            || trimmed.starts_with("[Tool error:")
            || trimmed.starts_with("[Result:")
            || trimmed.starts_with("[Image]")
        {
            continue;
        }
        if trimmed.is_empty() {
            continue;
        }
        kept.push(trimmed.to_string());
        if current_role == "user" {
            last_user = Some(trimmed.to_string());
        }
    }

    let mut out = kept.join("\n");
    // Over-weight the most recent user intent.
    if let Some(u) = last_user {
        out = format!("{u}\n{out}");
    }
    if out.trim().is_empty() {
        raw.to_string()
    } else {
        out
    }
}

/// Reciprocal Rank Fusion of multiple ranked lists.
pub(super) fn rrf(lists: &[Vec<(String, f32)>], k: f32, limit: usize) -> Vec<(String, f32)> {
    let mut fused: HashMap<String, f32> = HashMap::new();
    for list in lists {
        for (rank, (id, _)) in list.iter().enumerate() {
            *fused.entry(id.clone()).or_insert(0.0) += 1.0 / (k + rank as f32 + 1.0);
        }
    }
    let mut out: Vec<(String, f32)> = fused.into_iter().collect();
    out.sort_by(|a, b| b.1.total_cmp(&a.1));
    out.truncate(limit);
    out
}

/// Dynamic variable-k gate over a ranked, score-descending candidate list.
///
/// Produces a DYNAMIC number of items per query (including 0) instead of a fixed
/// top-k. This is the precision lever the no-LLM path needs: most turns have only
/// 0-2 relevant memories among hundreds, so a fixed top-5 injects mostly noise.
///
/// Rules (all relative to the top score, so scale-free across RRF/dense/bm25):
///   - `rel_floor`: keep item i only while `score[i] >= score[0] * rel_floor`.
///   - `drop_ratio`: stop as soon as an item is `< prev * drop_ratio` (a cliff in
///     the score curve marks the relevant/irrelevant boundary).
///   - `max_k`: hard upper bound (backstop).
///
/// Returns at least 1 item when the input is non-empty (the top candidate always
/// clears its own floor), so recall of a present top-1 is never lost.
#[allow(dead_code)] // Convenience wrapper; bench paths call dynamic_gate_abs directly.
fn dynamic_gate(
    ranked: &[(String, f32)],
    rel_floor: f32,
    drop_ratio: f32,
    max_k: usize,
) -> Vec<String> {
    dynamic_gate_abs(ranked, rel_floor, drop_ratio, max_k, 0.0)
}

/// Like `dynamic_gate`, but with an absolute-score floor on the TOP candidate:
/// if even the best hybrid score is below `abs_floor`, inject nothing. This is
/// what lets the zero-cost (no-LLM) path return 0 memories on no-memory turns
/// (the empty-gold queries), instead of always keeping top-1.
pub(super) fn dynamic_gate_abs(
    ranked: &[(String, f32)],
    rel_floor: f32,
    drop_ratio: f32,
    max_k: usize,
    abs_floor: f32,
) -> Vec<String> {
    if ranked.is_empty() {
        return Vec::new();
    }
    let top = ranked[0].1.max(f32::MIN_POSITIVE);
    if top < abs_floor {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut prev = top;
    for (id, score) in ranked.iter().take(max_k) {
        if out.is_empty() {
            out.push(id.clone());
            prev = *score;
            continue;
        }
        if *score < top * rel_floor {
            break;
        }
        if *score < prev * drop_ratio {
            break;
        }
        out.push(id.clone());
        prev = *score;
    }
    out
}

/// Dense ranking over a precomputed alt-embedding corpus.
pub(super) fn alt_dense_rank(
    query_emb: &[f32],
    corpus_emb: &[(String, Vec<f32>)],
    limit: usize,
) -> Vec<(String, f32)> {
    let refs: Vec<&[f32]> = corpus_emb.iter().map(|(_, v)| v.as_slice()).collect();
    let scores = embedding::batch_cosine_similarity(query_emb, &refs);
    let mut scored: Vec<(String, f32)> = corpus_emb
        .iter()
        .zip(scores)
        .map(|((id, _), s)| (id.clone(), s))
        .collect();
    scored.sort_by(|a, b| b.1.total_cmp(&a.1));
    scored.truncate(limit);
    scored
}

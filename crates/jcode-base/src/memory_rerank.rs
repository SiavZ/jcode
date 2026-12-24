// Purpose: Run single or consensus relevance judgments and compose precision or recall results.
// Invariants: Count usable ballots only, back off on transient failures and preserve omitted candidates only in recall mode.
// Outbound module/file tree:
// crates/jcode-base/src/memory_rerank.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/memory_rerank/ranking.rs
// ├── crates/jcode-base/src/memory_rerank/tests.rs
// ├── crates/jcode-base/src/memory_types.rs
// ├── crates/jcode-base/src/sidecar.rs
// ├── external: anyhow [runtime]
// ├── external: futures [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/memory_rerank.rs
// ├── crates/jcode-base/src/auth/status_cache/invalidation.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-base/src/memory_judge_metrics.rs
// ├── crates/jcode-base/src/memory_rerank/tests.rs
// ├── src/bin/memory_recall_bench/llm_rerank.rs
// └── src/bin/memory_recall_bench/llm_scoring.rs
//! Listwise LLM reranking of memory retrieval candidates (recall-5, Mode-2).
//!
//! Hybrid retrieval (`MemoryManager::find_similar_hybrid`) reliably pulls the
//! relevant memories into a top-N candidate pool, but ranks them poorly: on the
//! recall benchmark the pool holds ~99% of relevant memories yet only ~53% reach
//! the top 5. A reranker that reorders the existing pool closes most of that gap.
//!
//! A local cross-encoder (MS-MARCO) was tried and *hurt* recall (out-of-domain
//! for memory statements, and it chokes on noisy multi-message context). A
//! listwise LLM reranker, fed the *focused* query (latest user intent, with
//! system-reminder/tool noise stripped) and all candidates in one call, lifts
//! benchmark recall@5 0.53 -> 0.75 and precision@5 0.23 -> 0.35.
//!
//! This module is the single source of truth for that reranking, shared by the
//! offline benchmark (`memory_recall_bench`) and the live memory agent so the
//! shipped behavior matches what was measured. It is pure with respect to the
//! memory agent (depends only on `Sidecar` + `MemoryEntry`).

use std::collections::HashSet;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use crate::memory_types::MemoryEntry;
use crate::sidecar::{Sidecar, SidecarErrorKind};

/// System prompt instructing the model to rank candidates by usefulness.
pub const LLM_RERANK_SYSTEM: &str = "You re-rank stored MEMORIES by how useful each would be to surface to an AI coding agent for the CURRENT request. \
Order them best-first: a memory ranks high if a competent engineer would say knowing it specifically helps respond here (a relevant fact, preference, correction, or procedure). \
Off-topic, generic, or keyword-only matches rank low. \
Reply with ONLY a JSON array of candidate numbers, best first, e.g. [3,1,7]. Include only clearly useful candidates; omit ones that are not relevant. No prose.";

const TRANSIENT_FAILURE_BACKOFF: Duration = Duration::from_secs(30);
static FAILURE_BACKOFF_UNTIL: Mutex<Option<Instant>> = Mutex::new(None);
static REPORTED_PERMANENT_FAILURES: LazyLock<Mutex<HashSet<String>>> =
    LazyLock::new(|| Mutex::new(HashSet::new()));

fn failure_backoff_active() -> bool {
    let Ok(mut guard) = FAILURE_BACKOFF_UNTIL.lock() else {
        return false;
    };
    match *guard {
        Some(until) if until > Instant::now() => true,
        Some(_) => {
            *guard = None;
            false
        }
        None => false,
    }
}

fn record_failure_backoff() {
    if let Ok(mut guard) = FAILURE_BACKOFF_UNTIL.lock() {
        let candidate = Instant::now() + TRANSIENT_FAILURE_BACKOFF;
        if match *guard {
            Some(existing) => existing < candidate,
            None => true,
        } {
            *guard = Some(candidate);
        }
    }
}

fn report_permanent_failure_once(error: &anyhow::Error) {
    let message = error.to_string();
    let should_report = REPORTED_PERMANENT_FAILURES
        .lock()
        .map(|mut reported| reported.insert(message.clone()))
        .unwrap_or(true);
    if should_report {
        crate::logging::event_error(
            "Memory consensus judge permanently misconfigured; fix credentials or the configured memory model",
            [("error", message)],
        );
    }
}

/// Clear the process-wide judge circuit breaker after real auth state changes.
pub(crate) fn clear_failure_backoff() {
    if let Ok(mut guard) = FAILURE_BACKOFF_UNTIL.lock() {
        *guard = None;
    }
}

mod ranking;
use ranking::build_rerank_prompt_from_contents;
pub use ranking::{build_rerank_prompt, extract_ranking, parse_rerank_response};

/// Rerank `candidates` with a listwise LLM call.
///
/// Returns ALL candidates reordered best-first (callers truncate to their own
/// top-k). Candidates the model ranks are placed first in model order; any
/// candidate the model omits is appended afterwards in the original hybrid order
/// (so omitted-but-retrieved memories are never lost, just deprioritized).
///
/// How aggressively the reranker filters candidates.
///
/// The listwise LLM both *ranks* candidates and *omits* the ones it judges
/// irrelevant. These modes decide what to do with the omitted ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RerankMode {
    /// Precision-focused (default): inject ONLY the memories the model judged
    /// relevant, in model order. If the model keeps 2 of 50, return 2; if it
    /// keeps none, return none. Maximizes precision (nothing irrelevant is
    /// surfaced) at the cost of some recall.
    #[default]
    Precision,
    /// Recall-focused: model-ranked memories first, then the omitted candidates
    /// appended in hybrid order. The caller can then take a fixed top-k. Trades
    /// precision for recall (surfaces more, including model-rejected ones).
    Recall,
}

/// Rerank `candidates` with a listwise LLM call (precision-focused default).
///
/// Equivalent to [`rerank_candidates_with_mode`] with [`RerankMode::Precision`]:
/// returns ONLY the memories the model judged relevant, in model order (no
/// irrelevant padding). The caller still applies its own upper-bound cap (e.g.
/// `MAX_MEMORIES_PER_TURN`), so the injected set is `min(relevant_count, cap)`,
/// and empty when the model judges nothing relevant.
pub async fn rerank_candidates(
    sidecar: &Sidecar,
    focused_query: &str,
    candidates: Vec<(MemoryEntry, f32)>,
) -> Vec<MemoryEntry> {
    rerank_candidates_with_mode(sidecar, focused_query, candidates, RerankMode::Precision).await
}

/// Why a consensus rerank produced the result it did. Lets the caller attribute
/// "no-LLM memory mode" conversions exactly (see `memory_judge_metrics`).
///
/// Policy: the judge is the ONLY thing allowed to surface memory. On ANY judge
/// failure the rerank returns an EMPTY set (never hybrid order); the caller then
/// carries the previously judge-verified set so what surfaces is always
/// judge-vetted, never low-precision hybrid bloat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RerankOutcome {
    /// At least one judge produced a usable ballot; result is the judged set.
    Judged,
    /// Every judge failed (transport/timeout): returns EMPTY (caller carries the
    /// last judge-verified set).
    AllJudgesFailed,
    /// Single-judge response was unparseable garbage: returns EMPTY (caller
    /// carries the last judge-verified set).
    Unparseable,
    /// Single-judge transport error: returns EMPTY (caller carries the last
    /// judge-verified set).
    TransportError,
}

/// High-precision CONSENSUS rerank: run `votes` independent precision reranks
/// concurrently and keep ONLY the memories that at least `min_agree` of them
/// select. Two independent judges agreeing is what lifts injection precision to
/// ~1.0 (offline adjudication: single judge ~0.77 precision, 2-of-2 agreement
/// ~1.0, both with ~100% clean-rate on no-memory turns), at the cost of `votes`
/// LLM calls per fired turn. Output is ordered by descending agreement, then by
/// the best (lowest) rank any judge gave, so the most-agreed memories lead.
///
/// Robustness: judges that error/timeout simply contribute no votes (a blip
/// cannot force-inject). If EVERY judge fails to produce a usable response we
/// return EMPTY (the caller carries the last judge-verified set rather than
/// dropping to unvetted hybrid order). `votes <= 1` degenerates to a single
/// precision rerank.
pub async fn rerank_candidates_consensus(
    sidecar: &Sidecar,
    focused_query: &str,
    candidates: Vec<(MemoryEntry, f32)>,
    votes: usize,
    min_agree: usize,
) -> Vec<MemoryEntry> {
    rerank_candidates_consensus_attributed(sidecar, focused_query, candidates, votes, min_agree)
        .await
        .0
}

/// Like [`rerank_candidates_consensus`] but also returns *why* it produced the
/// result, so the live memory agent can attribute no-LLM conversions exactly.
pub async fn rerank_candidates_consensus_attributed(
    sidecar: &Sidecar,
    focused_query: &str,
    candidates: Vec<(MemoryEntry, f32)>,
    votes: usize,
    min_agree: usize,
) -> (Vec<MemoryEntry>, RerankOutcome) {
    if failure_backoff_active() {
        crate::logging::event_rate_limited(
            crate::logging::LogLevel::Info,
            "memory_consensus_judge_backoff",
            Duration::from_secs(60),
            "Memory consensus judge circuit breaker active; skipping LLM calls",
            Vec::<(&str, String)>::new(),
        );
        return (Vec::new(), RerankOutcome::AllJudgesFailed);
    }
    let votes = votes.max(1);
    let min_agree = min_agree.clamp(1, votes);
    if votes == 1 {
        return rerank_candidates_with_mode_attributed(
            sidecar,
            focused_query,
            candidates,
            RerankMode::Precision,
        )
        .await;
    }
    if candidates.is_empty() {
        // No candidates at all is not a conversion (there was nothing to judge).
        return (Vec::new(), RerankOutcome::Judged);
    }
    // NOTE: a single candidate is still JUDGED (no bypass). The judge is the only
    // thing allowed to surface memory, so even one item must clear it.

    let prompt = build_rerank_prompt_from_contents(
        focused_query,
        candidates.iter().map(|(entry, _)| entry.content.as_str()),
    );
    let n = candidates.len();

    // Fire `votes` independent reranks concurrently.
    let futures = (0..votes).map(|_| {
        let prompt = &prompt;
        async move {
            match sidecar.complete(LLM_RERANK_SYSTEM, prompt).await {
                Ok(resp) => extract_ranking(&resp, n), // Some([]) = nothing relevant
                Err(e) => {
                    match crate::sidecar::classify_error(&e) {
                        SidecarErrorKind::Transient => {
                            record_failure_backoff();
                            crate::logging::event_rate_limited(
                                crate::logging::LogLevel::Warn,
                                "memory_consensus_judge_failed",
                                Duration::from_secs(60),
                                "Memory consensus judge transiently failed; circuit breaker armed",
                                vec![("error", e.to_string())],
                            );
                        }
                        SidecarErrorKind::Permanent => report_permanent_failure_once(&e),
                    }
                    None // transport error = no vote
                }
            }
        }
    });
    let ballots: Vec<Option<Vec<usize>>> = futures::future::join_all(futures).await;

    let usable = ballots.iter().filter(|b| b.is_some()).count();
    if usable == 0 {
        // Every judge failed (transport). Surface NOTHING from this rerank; the
        // caller carries the last judge-verified set rather than injecting
        // unvetted hybrid order.
        crate::logging::info(
            "Memory consensus rerank: all judges failed; surfacing nothing (caller carries verified set)",
        );
        return (Vec::new(), RerankOutcome::AllJudgesFailed);
    }

    let kept = tally_consensus(&ballots, n, min_agree);

    crate::logging::info(&format!(
        "Memory consensus rerank: {usable}/{votes} judges, {} of {n} candidates met >={min_agree} agreement",
        kept.len()
    ));

    (
        compose_reranked(candidates, &kept, RerankMode::Precision),
        RerankOutcome::Judged,
    )
}

/// Pure consensus tally: given per-judge ballots (each an optional best-first
/// list of candidate indices), the candidate count `n`, and the agreement bar
/// `min_agree`, return the kept candidate indices ordered by votes descending
/// then by best (lowest) rank any judge assigned. `None` ballots (failed judges)
/// contribute no votes. Factored out so it is unit-testable without a `Sidecar`.
fn tally_consensus(ballots: &[Option<Vec<usize>>], n: usize, min_agree: usize) -> Vec<usize> {
    let mut vote_count = vec![0usize; n];
    let mut best_rank = vec![usize::MAX; n];
    for ballot in ballots.iter().flatten() {
        for (rank, &idx) in ballot.iter().enumerate() {
            if idx < n {
                vote_count[idx] += 1;
                best_rank[idx] = best_rank[idx].min(rank);
            }
        }
    }
    let mut kept: Vec<usize> = (0..n).filter(|&i| vote_count[i] >= min_agree).collect();
    kept.sort_by(|&a, &b| {
        vote_count[b]
            .cmp(&vote_count[a])
            .then(best_rank[a].cmp(&best_rank[b]))
    });
    kept
}

/// Rerank `candidates` with a listwise LLM call, choosing precision vs recall.
///
/// In [`RerankMode::Precision`] returns only the model-kept relevant memories in
/// model order. In [`RerankMode::Recall`] returns model-kept first then the
/// omitted candidates in hybrid order (so a fixed top-k still fills).
///
/// Failure handling (never regress below the hybrid baseline):
/// Failure handling (judge-only: never surface unvetted memory):
/// - LLM transport error -> EMPTY (caller carries last judge-verified set).
/// - response with no parseable JSON array (garbage) -> EMPTY (caller carries).
/// - response with a genuine empty array `[]` (model judged nothing relevant)
///   -> Precision: empty; Recall: hybrid order (a real verdict, not a failure).
pub async fn rerank_candidates_with_mode(
    sidecar: &Sidecar,
    focused_query: &str,
    candidates: Vec<(MemoryEntry, f32)>,
    mode: RerankMode,
) -> Vec<MemoryEntry> {
    rerank_candidates_with_mode_attributed(sidecar, focused_query, candidates, mode)
        .await
        .0
}

/// Like [`rerank_candidates_with_mode`] but also reports *why* it produced the
/// result so callers can attribute no-LLM conversions exactly.
pub async fn rerank_candidates_with_mode_attributed(
    sidecar: &Sidecar,
    focused_query: &str,
    candidates: Vec<(MemoryEntry, f32)>,
    mode: RerankMode,
) -> (Vec<MemoryEntry>, RerankOutcome) {
    if candidates.is_empty() {
        // Nothing to judge: not a conversion.
        return (Vec::new(), RerankOutcome::Judged);
    }
    // NOTE: a single candidate is still JUDGED (no bypass) so the judge stays the
    // only thing that can surface memory.

    let prompt = build_rerank_prompt_from_contents(
        focused_query,
        candidates.iter().map(|(entry, _)| entry.content.as_str()),
    );
    let n = candidates.len();

    let order = match sidecar.complete(LLM_RERANK_SYSTEM, &prompt).await {
        // Case 1 failure: network/transport error. Surface NOTHING; the caller
        // carries the last judge-verified set (never unvetted hybrid order).
        Err(e) => {
            crate::logging::info(&format!(
                "Memory rerank failed ({e}); surfacing nothing (caller carries verified set)"
            ));
            return (Vec::new(), RerankOutcome::TransportError);
        }
        Ok(resp) => match extract_ranking(&resp, n) {
            Some(order) => order,
            None => {
                // Case 3: model replied but with no usable JSON array (garbage).
                // Treat as failure, not as "nothing relevant".
                crate::logging::info(
                    "Memory rerank: unparseable response; surfacing nothing (caller carries verified set)",
                );
                return (Vec::new(), RerankOutcome::Unparseable);
            }
        },
    };

    if order.is_empty() {
        // Case 2: model returned a genuine empty array -> it judged NOTHING
        // relevant. Precision mode honors that (inject nothing); Recall mode
        // still surfaces the hybrid set. This IS a judge verdict (Judged), not a
        // failure conversion.
        return match mode {
            RerankMode::Precision => (Vec::new(), RerankOutcome::Judged),
            RerankMode::Recall => (
                candidates.into_iter().map(|(e, _)| e).collect(),
                RerankOutcome::Judged,
            ),
        };
    }

    (
        compose_reranked(candidates, &order, mode),
        RerankOutcome::Judged,
    )
}

/// Pure composition step: given the candidates and the model's ranking
/// (0-based indices, best-first), produce the final entry list per `mode`.
/// Precision keeps only ranked entries; Recall appends omitted ones in hybrid
/// order. Factored out so it is unit-testable without a `Sidecar`.
fn compose_reranked(
    candidates: Vec<(MemoryEntry, f32)>,
    order: &[usize],
    mode: RerankMode,
) -> Vec<MemoryEntry> {
    let n = candidates.len();
    let ranked_set: HashSet<usize> = order.iter().copied().collect();
    let mut entries: Vec<Option<MemoryEntry>> =
        candidates.into_iter().map(|(e, _)| Some(e)).collect();

    let mut out: Vec<MemoryEntry> = Vec::with_capacity(n);
    // Model-ranked (relevant) candidates first, in model order.
    for &idx in order {
        if let Some(entry) = entries.get_mut(idx).and_then(Option::take) {
            out.push(entry);
        }
    }
    // Recall mode also appends the omitted candidates in original hybrid order.
    if mode == RerankMode::Recall {
        for (idx, slot) in entries.iter_mut().enumerate() {
            if !ranked_set.contains(&idx)
                && let Some(entry) = slot.take()
            {
                out.push(entry);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests;

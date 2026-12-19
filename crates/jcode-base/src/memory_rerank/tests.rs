// Purpose: Check prompt equivalence, ranking cleanup, vote agreement and transient backoff.
// Invariants: Preserve borrowed prompt output after input drop and keep permanent failures from arming transient backoff.
// Outbound module/file tree:
// crates/jcode-base/src/memory_rerank/tests.rs
// ├── crates/jcode-base/src/memory_rerank.rs
// ├── crates/jcode-base/src/memory_rerank/ranking.rs
// ├── crates/jcode-base/src/memory_types.rs
// ├── crates/jcode-base/src/sidecar.rs
// └── external: anyhow [test]
use super::*;

#[test]
fn parse_rerank_response_basic() {
    assert_eq!(parse_rerank_response("[3,1,2]", 3), vec![2, 0, 1]);
}

#[test]
fn parse_rerank_response_dedups_and_bounds() {
    // 9 is out of range (n=3), duplicate 1 dropped, 0 invalid (1-based).
    assert_eq!(parse_rerank_response("[1, 9, 1, 2, 0]", 3), vec![0, 1]);
}

#[test]
fn parse_rerank_response_tolerates_prose() {
    assert_eq!(
        parse_rerank_response("Here is the ranking: [2,1] (best first)", 2),
        vec![1, 0]
    );
}

#[test]
fn parse_rerank_response_empty_on_garbage() {
    assert!(parse_rerank_response("no array here", 5).is_empty());
    assert!(parse_rerank_response("][", 5).is_empty());
}

#[test]
fn extract_ranking_distinguishes_empty_array_from_no_array() {
    // Genuine empty array -> Some(empty): model judged nothing relevant.
    assert_eq!(extract_ranking("[]", 5), Some(vec![]));
    assert_eq!(extract_ranking("nothing relevant: []", 5), Some(vec![]));
    // No array at all -> None: unparseable, caller must treat as failure.
    assert_eq!(extract_ranking("I could not find anything", 5), None);
    assert_eq!(extract_ranking("][", 5), None);
    // Valid ranking -> Some(indices).
    assert_eq!(extract_ranking("[2,1]", 2), Some(vec![1, 0]));
}

fn mem(id: &str) -> MemoryEntry {
    let mut e = MemoryEntry::new(crate::memory_types::MemoryCategory::Fact, id);
    e.id = id.to_string();
    e
}

fn cands(ids: &[&str]) -> Vec<(MemoryEntry, f32)> {
    ids.iter()
        .rev()
        .enumerate()
        .map(|(i, id)| (mem(id), i as f32))
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect()
}

#[test]
fn compose_precision_keeps_only_ranked() {
    // Pool a,b,c,d; model keeps only c then a (order [2,0]).
    let pool = cands(&["a", "b", "c", "d"]);
    let out = compose_reranked(pool, &[2, 0], RerankMode::Precision);
    let ids: Vec<&str> = out.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(
        ids,
        vec!["c", "a"],
        "precision returns ONLY model-kept, in model order"
    );
}

#[test]
fn compose_recall_appends_omitted_in_hybrid_order() {
    let pool = cands(&["a", "b", "c", "d"]);
    let out = compose_reranked(pool, &[2, 0], RerankMode::Recall);
    let ids: Vec<&str> = out.iter().map(|e| e.id.as_str()).collect();
    // ranked (c,a) first, then omitted (b,d) in original order.
    assert_eq!(ids, vec!["c", "a", "b", "d"]);
}

#[test]
fn build_prompt_numbers_candidates_one_based() {
    let cands = vec![
        ("a".to_string(), "first memory".to_string()),
        ("b".to_string(), "second memory".to_string()),
    ];
    let p = build_rerank_prompt("fix the scroll bug", &cands);
    assert!(p.contains("CURRENT REQUEST:\nfix the scroll bug"));
    assert!(p.contains("1. first memory"));
    assert!(p.contains("2. second memory"));
}

// Frozen pre-borrowing implementation, to guard byte-for-byte prompt parity.
fn legacy_prompt(query: &str, candidates: &[(String, String)]) -> String {
    let count = query.chars().count();
    let q: String = query.chars().skip(count.saturating_sub(4000)).collect();
    let mut prompt = String::from("CURRENT REQUEST:\n");
    prompt.push_str(&q);
    prompt.push_str("\n\nCANDIDATE MEMORIES:\n");
    for (i, (_, content)) in candidates.iter().enumerate() {
        let content: String = content.chars().take(600).collect();
        prompt.push_str(&format!("{}. {}\n", i + 1, content.replace('\n', " ")));
    }
    prompt.push_str("\nReturn candidate numbers ranked best-first as a JSON array.");
    prompt
}

#[test]
fn borrowed_prompt_matches_legacy_exactly() {
    let cases = [
        (String::new(), vec![]),
        (
            "修正 🦀\nrequest\r\n".to_owned(),
            vec![
                (
                    "ignored identifier".to_owned(),
                    "café\n記憶🦀\r\n".to_owned(),
                ),
                (String::new(), String::new()),
            ],
        ),
        (
            format!("discarded prefix{}", "界🦀".repeat(2100)),
            vec![
                (
                    "large id".repeat(1000),
                    format!("{}TAIL", "é\n🦀".repeat(1000)),
                ),
                ("boundary".to_owned(), "界".repeat(600)),
                ("over boundary".to_owned(), "🦀".repeat(601)),
            ],
        ),
    ];
    for (query, candidates) in cases {
        let expected = legacy_prompt(&query, &candidates);
        assert_eq!(build_rerank_prompt(&query, &candidates), expected);
        assert_eq!(
            build_rerank_prompt_from_contents(
                &query,
                candidates.iter().map(|(_, content)| content.as_str()),
            ),
            expected,
        );
    }
}

#[test]
fn borrowed_prompt_owns_only_formatted_output() {
    let prompt = {
        let mut candidates = cands(&["temporary"]);
        candidates[0].0.content = format!("{}discarded tail", "界\n".repeat(300));
        let prompt = build_rerank_prompt_from_contents(
            "old prefix".repeat(1000).as_str(),
            candidates.iter().map(|(entry, _)| entry.content.as_str()),
        );
        // The synchronous helper's result does not retain any candidate borrow.
        candidates.clear();
        prompt
    };
    assert!(!prompt.contains("discarded tail"));
    assert!(prompt.contains(&format!("1. {}\n", "界 ".repeat(300))));
}

#[test]
fn tally_consensus_requires_agreement() {
    // Two judges. Candidate 0 picked by both, 1 by one, 2 by neither.
    let ballots = vec![Some(vec![0, 1]), Some(vec![0])];
    // min_agree=2: only candidate 0 survives.
    assert_eq!(tally_consensus(&ballots, 3, 2), vec![0]);
    // min_agree=1: 0 and 1 survive (0 first: more votes).
    assert_eq!(tally_consensus(&ballots, 3, 1), vec![0, 1]);
}

#[test]
fn tally_consensus_orders_by_votes_then_rank() {
    // 3 judges. c2 gets 3 votes, c0 gets 2, c1 gets 2 but ranked worse.
    let ballots = vec![Some(vec![2, 0, 1]), Some(vec![2, 0]), Some(vec![2, 1])];
    // votes: c2=3, c0=2, c1=2. c0 ranked above c1 (best_rank 1 vs 1? c0 best
    // rank 1, c1 best rank 1 too) -> stable by index. Top should be c2.
    let kept = tally_consensus(&ballots, 3, 2);
    assert_eq!(kept[0], 2, "unanimous candidate leads");
    assert!(kept.contains(&0) && kept.contains(&1));
}

#[test]
fn tally_consensus_ignores_failed_ballots() {
    // One real judge + one failed (None). min_agree=1 still works off the
    // single usable ballot; a failed judge contributes no votes.
    let ballots = vec![Some(vec![1, 0]), None];
    assert_eq!(tally_consensus(&ballots, 2, 1), vec![1, 0]);
    // min_agree=2 with only one usable judge -> nothing meets the bar.
    assert!(tally_consensus(&ballots, 2, 2).is_empty());
}

#[test]
fn tally_consensus_empty_when_no_votes() {
    let ballots = vec![Some(vec![]), Some(vec![])];
    assert!(tally_consensus(&ballots, 3, 1).is_empty());
}

#[test]
fn transient_judge_failure_backoff_arms_and_auth_invalidation_clears_it() {
    clear_failure_backoff();
    assert!(!failure_backoff_active());
    record_failure_backoff();
    assert!(failure_backoff_active());
    clear_failure_backoff();
    assert!(!failure_backoff_active());
}

#[test]
fn permanent_judge_failure_does_not_arm_backoff() {
    clear_failure_backoff();
    let error = anyhow::anyhow!("Claude API error (404 Not Found): not_found_error");
    assert_eq!(
        crate::sidecar::classify_error(&error),
        SidecarErrorKind::Permanent
    );
    report_permanent_failure_once(&error);
    assert!(!failure_backoff_active());
}

// Purpose: Measure when a topic change should start a new recall.
// Invariants: Sessions are read only.
// Outbound module/file tree:
// src/bin/memory_recall_bench/topic_gate.rs
// ├── crates/jcode-base/src/embedding.rs
// ├── crates/jcode-base/src/memory.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/session.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── src/bin/memory_recall_bench.rs
// ├── src/bin/memory_recall_bench/corpus.rs
// └── src/bin/memory_recall_bench/retrievers.rs
use super::corpus::Corpus;
use super::retrievers::{Bm25, dense_retrieve, rrf};
use super::{dirs_home, parse_kv};
use anyhow::Result;
use jcode::embedding;
use jcode::memory::format_context_for_relevance;
use jcode::session::Session;
use std::path::{Path, PathBuf};

/// Measure the topic-stability gate: replay real sessions turn-by-turn, embed
/// each live query window, and decide whether the expensive LLM rerank would
/// fire. The gate skips the rerank when the current context is highly similar
/// (cosine >= threshold) to the embedding captured the last time the rerank
/// actually ran. This quantifies the activation-reduction the gate buys on real
/// traffic. We sweep several thresholds and report fire-rate per threshold.
pub(super) fn cmd_gate(args: &[String]) -> Result<()> {
    let opts = parse_kv(args);
    let sessions_dir = opts
        .get("sessions")
        .cloned()
        .unwrap_or_else(|| format!("{}/.jcode/sessions", dirs_home().display()));
    let max_sessions: usize = opts
        .get("max_sessions")
        .and_then(|s| s.parse().ok())
        .unwrap_or(60);
    let working_dir_filter = opts.get("working_dir").cloned();
    // Thresholds to sweep. A turn FIRES the rerank when cosine(current, last_fired)
    // < threshold (topic moved enough) OR it is the first turn of the session.
    let thresholds: Vec<f32> = opts
        .get("thresholds")
        .map(|s| s.split(',').filter_map(|x| x.trim().parse().ok()).collect())
        .unwrap_or_else(|| vec![0.80, 0.85, 0.90, 0.93, 0.95]);

    // Candidate-pool stability gate: retrieve the hybrid top-k pool per turn and
    // skip the rerank when the pool id-set is unchanged (or Jaccard >= pool_thr)
    // versus the last fired turn. This is the stronger signal: if retrieval
    // surfaces the same memories, the rerank answer cannot change. Requires
    // --corpus to load the same graph production retrieves from.
    let pool_k: usize = opts
        .get("pool_k")
        .and_then(|s| s.parse().ok())
        .unwrap_or(10);
    let pool_thr: f32 = opts
        .get("pool_thr")
        .and_then(|s| s.parse().ok())
        .unwrap_or(1.0);
    let corpus_pool = match opts.get("corpus") {
        Some(p) => {
            let c = Corpus::load_graph_file(Path::new(p))?;
            let bm = Bm25::build(&c);
            Some((c, bm))
        }
        None => None,
    };
    // Pool-gate tallies.
    let mut pool_fires = 0usize;
    let mut pool_total = 0usize;
    // Novelty-gate tallies: fire only when the top-k hybrid pool contains at
    // least one memory NOT already surfaced this session (the natural trigger,
    // since already-injected memories are filtered out before reranking). Also
    // apply an optional min-cadence (>= cadence turns since last fire).
    let cadence: usize = opts
        .get("cadence")
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let mut nov_fires = 0usize;
    let mut nov_total = 0usize;
    // Production-faithful gate: mirrors memory_agent::should_run_rerank exactly.
    // Fires when first-turn OR topic_changed (cosine < TOPIC_CHANGE_THRESHOLD vs
    // last embedding) OR turns_since_last_rerank >= prod_cadence. This captures
    // the real fire-rate (above 1/N because topic jumps + first turn fire extra).
    let prod_cadence: usize = opts
        .get("prod_cadence")
        .and_then(|s| s.parse().ok())
        .unwrap_or(3);
    const TOPIC_CHANGE_THRESHOLD: f32 = 0.3;
    let mut prod_fires = 0usize;
    let mut prod_total = 0usize;
    let mut prod_topic_fires = 0usize;
    let mut prod_cadence_fires = 0usize;

    let mut sessions: Vec<(PathBuf, std::time::SystemTime)> = std::fs::read_dir(&sessions_dir)?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.extension().and_then(|s| s.to_str()) == Some("json")
                && p.file_name()
                    .and_then(|s| s.to_str())
                    .map(|n| n.starts_with("session_"))
                    .unwrap_or(false)
        })
        .filter_map(|p| {
            let mtime = std::fs::metadata(&p).ok()?.modified().ok()?;
            Some((p, mtime))
        })
        .collect();
    sessions.sort_by_key(|s| std::cmp::Reverse(s.1));

    // Per-threshold tallies.
    let mut fires = vec![0usize; thresholds.len()];
    let mut total_turns = 0usize;
    let mut used_sessions = 0usize;
    // Collect consecutive-turn similarities for a distribution summary.
    let mut consec_sims: Vec<f32> = Vec::new();

    for (path, _) in sessions {
        if used_sessions >= max_sessions {
            break;
        }
        let bytes = match std::fs::read(&path) {
            Ok(b) => b,
            Err(_) => continue,
        };
        let session: Session = match serde_json::from_slice(&bytes) {
            Ok(s) => s,
            Err(_) => continue,
        };
        if let Some(filter) = &working_dir_filter
            && session.working_dir.as_deref() != Some(filter.as_str())
        {
            continue;
        }
        let messages: Vec<_> = session.messages.iter().map(|m| m.to_message()).collect();
        // Every user turn is a relevance-check opportunity (production runs the
        // check after each user message). Skip the first two bootstrap turns to
        // match the query-sampling convention.
        let user_turns: Vec<usize> = messages
            .iter()
            .enumerate()
            .filter(|(_, m)| matches!(m.role, jcode::message::Role::User))
            .map(|(i, _)| i)
            .skip(2)
            .collect();
        if user_turns.len() < 2 {
            continue;
        }
        // Cap turns per session to keep CPU-embedding time bounded; sample evenly.
        let max_turns: usize = opts
            .get("max_turns")
            .and_then(|s| s.parse().ok())
            .unwrap_or(20);
        let user_turns: Vec<usize> = if user_turns.len() > max_turns {
            let step = user_turns.len() / max_turns;
            user_turns
                .into_iter()
                .step_by(step.max(1))
                .take(max_turns)
                .collect()
        } else {
            user_turns
        };

        // Embed each turn's live window once.
        let mut embs: Vec<Vec<f32>> = Vec::with_capacity(user_turns.len());
        for &turn in &user_turns {
            let window = &messages[..=turn];
            let query = format_context_for_relevance(window);
            if query.len() < 30 {
                embs.push(Vec::new());
                continue;
            }
            embs.push(embedding::embed(&query).unwrap_or_default());
        }

        // Consecutive similarity distribution.
        for w in embs.windows(2) {
            if !w[0].is_empty() && !w[1].is_empty() {
                consec_sims.push(embedding::cosine_similarity(&w[0], &w[1]));
            }
        }

        // Production-faithful gate sim: mirror should_run_rerank over the turn
        // sequence. turn_count increments each turn; topic_changed compares to
        // the PREVIOUS turn's embedding (matches prod's last_context_embedding,
        // which is updated every turn before the gate).
        {
            let mut last_rerank_turn: Option<usize> = None;
            let mut prev_emb: Option<&Vec<f32>> = None;
            for (turn_count, emb) in embs.iter().enumerate() {
                if emb.is_empty() {
                    continue;
                }
                let topic_changed = match prev_emb {
                    Some(p) => embedding::cosine_similarity(emb, p) < TOPIC_CHANGE_THRESHOLD,
                    None => false,
                };
                prod_total += 1;
                let fire = if topic_changed {
                    prod_topic_fires += 1;
                    true
                } else {
                    match last_rerank_turn {
                        None => true,
                        Some(last) => {
                            let due = prod_cadence <= 1
                                || turn_count.saturating_sub(last) >= prod_cadence;
                            if due {
                                prod_cadence_fires += 1;
                            }
                            due
                        }
                    }
                };
                if fire {
                    prod_fires += 1;
                    last_rerank_turn = Some(turn_count);
                }
                prev_emb = Some(emb);
            }
        }

        // Simulate the gate per threshold over this session's turn sequence.
        for (ti, &thr) in thresholds.iter().enumerate() {
            let mut last_fired: Option<&Vec<f32>> = None;
            for emb in &embs {
                if emb.is_empty() {
                    continue;
                }
                let fire = match last_fired {
                    None => true, // first real turn always fires
                    Some(prev) => embedding::cosine_similarity(emb, prev) < thr,
                };
                if fire {
                    fires[ti] += 1;
                    last_fired = Some(emb);
                }
            }
        }
        // Total turns counted once (use first threshold's traversal count basis:
        // every non-empty embedding is one opportunity).
        total_turns += embs.iter().filter(|e| !e.is_empty()).count();

        // Pool-stability gate: for each turn, retrieve the hybrid top-k pool and
        // compare its id-set to the last FIRED pool. Fire when Jaccard < pool_thr.
        if let Some((corpus, bm25)) = corpus_pool.as_ref() {
            let mut last_pool: Option<std::collections::HashSet<String>> = None;
            // Novelty state: ids already surfaced this session, and turns since
            // the last novelty-fire (for the cadence floor).
            let mut surfaced: std::collections::HashSet<String> = std::collections::HashSet::new();
            let mut since_fire = usize::MAX;
            for (idx, &turn) in user_turns.iter().enumerate() {
                let emb = &embs[idx];
                if emb.is_empty() {
                    continue;
                }
                let window = &messages[..=turn];
                let query = format_context_for_relevance(window);
                let dense = dense_retrieve(emb, corpus, 0.0, pool_k, false);
                let lex = bm25.search(&query, pool_k);
                let pool = rrf(&[dense, lex], 60.0, pool_k);
                let ids: std::collections::HashSet<String> =
                    pool.into_iter().map(|(id, _)| id).collect();
                pool_total += 1;

                // Novelty gate: is there any candidate not yet surfaced? Combined
                // with the cadence floor. Computed before `ids` is moved below.
                nov_total += 1;
                let has_new = ids.iter().any(|id| !surfaced.contains(id));
                let cadence_ok = since_fire == usize::MAX || since_fire >= cadence;
                if has_new && cadence_ok {
                    nov_fires += 1;
                    since_fire = 0;
                    for id in &ids {
                        surfaced.insert(id.clone());
                    }
                } else if since_fire != usize::MAX {
                    since_fire += 1;
                }

                let fire = match &last_pool {
                    None => true,
                    Some(prev) => {
                        let inter = ids.intersection(prev).count() as f32;
                        let uni = ids.union(prev).count().max(1) as f32;
                        (inter / uni) < pool_thr
                    }
                };
                if fire {
                    pool_fires += 1;
                    last_pool = Some(ids);
                }
            }
        }

        used_sessions += 1;
        if used_sessions.is_multiple_of(5) {
            eprintln!("  ...{used_sessions} sessions, {total_turns} turns embedded");
        }
    }

    consec_sims.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let pct = |p: f32| {
        if consec_sims.is_empty() {
            return f32::NAN;
        }
        let idx = ((consec_sims.len() as f32 - 1.0) * p).round() as usize;
        consec_sims[idx]
    };
    let mean = if consec_sims.is_empty() {
        f32::NAN
    } else {
        consec_sims.iter().sum::<f32>() / consec_sims.len() as f32
    };

    println!(
        "Gate simulation over {used_sessions} sessions, {total_turns} relevance-check opportunities"
    );
    println!(
        "Consecutive-turn cosine: mean={:.3} p10={:.3} p25={:.3} p50={:.3} p75={:.3} p90={:.3}",
        mean,
        pct(0.10),
        pct(0.25),
        pct(0.50),
        pct(0.75),
        pct(0.90),
    );
    println!("\nthreshold  fire_rate  fires/total  amortization (1/fire_rate)");
    for (ti, &thr) in thresholds.iter().enumerate() {
        let rate = fires[ti] as f32 / total_turns.max(1) as f32;
        println!(
            "  {:.2}      {:6.1}%   {:>5}/{:<5}  {:.2}x fewer calls",
            thr,
            rate * 100.0,
            fires[ti],
            total_turns,
            if rate > 0.0 { 1.0 / rate } else { 0.0 }
        );
    }

    if corpus_pool.is_some() && pool_total > 0 {
        let rate = pool_fires as f32 / pool_total as f32;
        println!(
            "\nPool-stability gate (top-{pool_k}, Jaccard>={pool_thr:.2} -> skip):\n  \
             fire_rate {:.1}%  {pool_fires}/{pool_total}  {:.2}x fewer calls",
            rate * 100.0,
            if rate > 0.0 { 1.0 / rate } else { 0.0 }
        );
        let nrate = nov_fires as f32 / nov_total.max(1) as f32;
        println!(
            "Novelty gate (fire only if pool has an un-surfaced memory; cadence>={cadence}):\n  \
             fire_rate {:.1}%  {nov_fires}/{nov_total}  {:.2}x fewer calls",
            nrate * 100.0,
            if nrate > 0.0 { 1.0 / nrate } else { 0.0 }
        );
    }

    // Production-faithful gate result (always printed; needs no corpus).
    if prod_total > 0 {
        let rate = prod_fires as f32 / prod_total as f32;
        println!(
            "\nPRODUCTION gate (should_run_rerank, cadence={prod_cadence}, topic-override @cos<{:.1}):\n  \
             fire_rate {:.1}%  {prod_fires}/{prod_total}  {:.2}x fewer calls\n  \
             breakdown: {prod_topic_fires} topic-override fires + {prod_cadence_fires} cadence-due fires (+ first-turn)",
            TOPIC_CHANGE_THRESHOLD,
            rate * 100.0,
            if rate > 0.0 { 1.0 / rate } else { 0.0 },
        );
    }
    Ok(())
}

// Purpose: Run the metrics stages in order and write recall, precision and injection results.
// Invariants: Origin memories of a query are removed before scoring.
// Outbound module/file tree:
// src/bin/memory_recall_bench/metrics.rs
// ├── crates/jcode-base/src/embedding.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── src/bin/memory_recall_bench.rs
// ├── src/bin/memory_recall_bench/config_ranking.rs
// ├── src/bin/memory_recall_bench/corpus.rs
// ├── src/bin/memory_recall_bench/embedding_backends.rs
// ├── src/bin/memory_recall_bench/llm_rerank.rs
// ├── src/bin/memory_recall_bench/llm_scoring.rs
// ├── src/bin/memory_recall_bench/metrics_run.rs
// ├── src/bin/memory_recall_bench/query_replay.rs
// ├── src/bin/memory_recall_bench/ranking_metrics.rs
// ├── src/bin/memory_recall_bench/retrievers.rs
// └── src/bin/memory_recall_bench/score_cost.rs
use super::bench_root;
use super::config_ranking::rank_query;
use super::embedding_backends::Backends;
use super::llm_rerank::rerank_judged_queries;
use super::llm_scoring::score_judged_queries;
use super::metrics_run::MetricsRun;
use super::ranking_metrics::{ndcg_at, precision_at, reciprocal_rank};
use super::retrievers::{dense_retrieve, dynamic_gate_abs, rrf};
use super::score_cost::ScoreMap;
use anyhow::Result;
use jcode::embedding;
use std::collections::HashSet;

pub(super) fn cmd_metrics(args: &[String]) -> Result<()> {
    let run = MetricsRun::load(args)?;
    let backends = Backends::load(&run)?;
    let (llm_rerank_map, llm_cost) = rerank_judged_queries(&run)?;
    let (llm_score_map, llm_cost) = score_judged_queries(&run, llm_cost)?;

    let mut recall5 = 0.0;
    let mut recall10 = 0.0;
    let mut precision5 = 0.0;
    let mut precision10 = 0.0;
    let mut mrr = 0.0;
    let mut ndcg = 0.0;
    let mut judged = 0usize;
    let mut total_injected = 0usize;
    let (empty_q, empty_clean, empty_injected) = empty_gold_injections(&run, &llm_score_map)?;

    for q in &run.queries {
        let Some(rel) = run.gold.get(&q.qid) else {
            continue;
        };
        if rel.is_empty() {
            continue;
        }
        // A failed rerank call leaves its query out of the map: nothing to score.
        if !llm_rerank_map.is_empty() && !llm_rerank_map.contains_key(&q.qid) {
            continue;
        }
        judged += 1;
        let origin: HashSet<&String> = q.origin_memory_ids.iter().collect();
        let ranked = rank_query(&run, &backends, &llm_rerank_map, &llm_score_map, q, rel)?;
        let ranked: Vec<String> = ranked
            .into_iter()
            .filter(|id| !origin.contains(id))
            .collect();
        let rel_set: HashSet<&String> = rel.iter().collect();
        total_injected += ranked.len();

        recall5 += recall_at(&ranked, &rel_set, 5);
        recall10 += recall_at(&ranked, &rel_set, 10);
        precision5 += precision_at(&ranked, &rel_set, 5);
        precision10 += precision_at(&ranked, &rel_set, 10);
        mrr += reciprocal_rank(&ranked, &rel_set);
        ndcg += ndcg_at(&ranked, &rel_set, 10);
    }

    let n = judged.max(1) as f32;
    let result = serde_json::json!({
        "config": run.config,
        "corpus": run.graph_file,
        "queries_judged": judged,
        "recall@5": recall5 / n,
        "recall@10": recall10 / n,
        "precision@5": precision5 / n,
        "precision@10": precision10 / n,
        "mrr": mrr / n,
        "ndcg@10": ndcg / n,
        "avg_injected": total_injected as f32 / n,
        "llm_calls_per_turn": llm_cost.map(|cost| cost.0),
        "llm_prompt_tok": llm_cost.map(|cost| cost.1),
        "llm_output_tok": llm_cost.map(|cost| cost.2),
        // Bloat metrics on EMPTY-gold queries (should inject 0). Only meaningful
        // for query-adaptive configs; 0 counts when not measured.
        "empty_gold_queries": empty_q,
        "empty_gold_clean_rate": if empty_q > 0 { empty_clean as f32 / empty_q as f32 } else { 0.0 },
        "empty_gold_avg_injected": if empty_q > 0 { empty_injected as f32 / empty_q as f32 } else { 0.0 },
    });
    let out_path = bench_root().join(format!("results/{}.json", run.config));
    std::fs::write(&out_path, serde_json::to_string_pretty(&result)?)?;
    println!("{}", serde_json::to_string_pretty(&result)?);
    Ok(())
}

/// Returns (queries measured, queries with nothing injected, memories injected).
fn empty_gold_injections(
    run: &MetricsRun,
    llm_score_map: &ScoreMap,
) -> Result<(usize, usize, usize)> {
    let config = run.config.as_str();
    // Full-set "bloat" accounting over EMPTY-gold queries (the ones that should
    // inject NOTHING, e.g. a UI task that needs no memory). These dominate real
    // usage (122/150 here) and are where context bloat actually happens, but the
    // recall/precision@k loop below skips them. We measure them only for configs
    // whose selection is query-adaptive (can return 0): the no-LLM dynamic gate
    // and the LLM selectors. Fixed top-k always injects k here by construction.
    let empty_aware = matches!(
        config,
        "hybrid_dyn"
            | "oracle_dyn"
            | "llm_rerank"
            | "llm_strict"
            | "llm_judge"
            | "llm_scored"
            | "llm_scored_cached"
            | "llm_ensemble"
    );
    let mut empty_q = 0usize;
    let mut empty_clean = 0usize; // empty-gold queries where we injected 0 (good)
    let mut empty_injected = 0usize; // total wrongly-injected memories on empty-gold
    if empty_aware {
        for q in &run.queries {
            // An unjudged query (no gold record) is not known to need nothing.
            if run.gold.get(&q.qid).is_none_or(|rel| !rel.is_empty()) {
                continue;
            }
            empty_q += 1;
            let origin: HashSet<&String> = q.origin_memory_ids.iter().collect();
            let injected: Vec<String> = match config {
                "hybrid_dyn" => {
                    let q_emb = embedding::embed(&q.query)?;
                    let dense = dense_retrieve(&q_emb, &run.corpus, 0.0, 50, false);
                    let lex = run.bm25.search(&q.query, 50);
                    let pool = rrf(&[dense, lex], 60.0, 50);
                    dynamic_gate_abs(
                        &pool,
                        run.gate_floor,
                        run.gate_drop,
                        run.gate_max,
                        run.gate_abs,
                    )
                }
                "oracle_dyn" => Vec::new(), // gold is empty -> oracle injects nothing
                "llm_scored" | "llm_scored_cached" | "llm_ensemble" => {
                    // Only `llm_ensemble --all_queries=1` scores these queries; one
                    // that was never scored is not a clean one.
                    let Some(mut scored) = llm_score_map.get(&q.qid).cloned() else {
                        empty_q -= 1;
                        continue;
                    };
                    scored.sort_by(|a, b| b.1.total_cmp(&a.1));
                    scored
                        .into_iter()
                        .filter(|(_, s)| *s >= run.score_threshold)
                        .take(run.gate_max)
                        .map(|(id, _)| id)
                        .collect()
                }
                // LLM keep/drop selectors: not precomputed for empty-gold queries
                // (the rerank map only covers judged queries), so skip scoring them
                // here rather than fire extra LLM calls.
                _ => {
                    empty_q -= 1;
                    continue;
                }
            };
            let injected: Vec<String> = injected
                .into_iter()
                .filter(|id| !origin.contains(id))
                .collect();
            if injected.is_empty() {
                empty_clean += 1;
            }
            empty_injected += injected.len();
        }
    }
    Ok((empty_q, empty_clean, empty_injected))
}

fn recall_at(ranked: &[String], rel: &HashSet<&String>, k: usize) -> f32 {
    if rel.is_empty() {
        return 0.0;
    }
    let hit = ranked.iter().take(k).filter(|id| rel.contains(id)).count();
    hit as f32 / rel.len() as f32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::corpus::Corpus;
    use crate::query_replay::QueryRecord;
    use crate::retrievers::Bm25;

    /// A `llm_scored` run over q1 and q2; `empty_gold` names the judged ones.
    fn scored_run(empty_gold: &[&str]) -> MetricsRun {
        let corpus = Corpus {
            memories: Vec::new(),
            expand_edges: Default::default(),
        };
        MetricsRun {
            opts: Default::default(),
            graph_file: String::new(),
            config: "llm_scored".into(),
            bm25: Bm25::build(&corpus),
            corpus,
            queries: ["q1", "q2"]
                .map(|qid| QueryRecord {
                    qid: qid.into(),
                    session: String::new(),
                    turn: 0,
                    query: String::new(),
                    origin_memory_ids: Vec::new(),
                })
                .into(),
            gold: empty_gold
                .iter()
                .map(|qid| (qid.to_string(), Vec::new()))
                .collect(),
            rerank_pool: 50,
            gate_floor: 0.55,
            gate_drop: 0.80,
            gate_max: 5,
            gate_abs: 0.0,
            content_by_id: Default::default(),
            score_threshold: 80.0,
        }
    }

    #[test]
    fn unjudged_queries_are_not_empty_gold() -> Result<()> {
        let counts = empty_gold_injections(&scored_run(&[]), &ScoreMap::new())?;
        assert_eq!(counts, (0, 0, 0));
        Ok(())
    }

    #[test]
    fn unscored_queries_do_not_count_as_clean() -> Result<()> {
        let run = scored_run(&["q1", "q2"]);
        assert_eq!(empty_gold_injections(&run, &ScoreMap::new())?, (0, 0, 0));

        let below = ScoreMap::from([("q1".into(), vec![("m".into(), 10.0)])]);
        assert_eq!(empty_gold_injections(&run, &below)?, (1, 1, 0));

        let above = ScoreMap::from([("q1".into(), vec![("m".into(), 90.0)])]);
        assert_eq!(empty_gold_injections(&run, &above)?, (1, 0, 1));
        Ok(())
    }
}

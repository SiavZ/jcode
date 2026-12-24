// Purpose: Score every judged query with a model or replay the saved scores.
// Invariants: A cached run makes no model call.
// Outbound module/file tree:
// src/bin/memory_recall_bench/llm_scoring.rs
// ├── crates/jcode-base/src/embedding.rs
// ├── crates/jcode-base/src/memory_rerank.rs
// ├── crates/jcode-base/src/sidecar.rs
// ├── external: anyhow [runtime]
// ├── external: futures [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// ├── src/bin/memory_recall_bench.rs
// ├── src/bin/memory_recall_bench/judge.rs
// ├── src/bin/memory_recall_bench/llm_prompts.rs
// ├── src/bin/memory_recall_bench/metrics_run.rs
// ├── src/bin/memory_recall_bench/retrievers.rs
// └── src/bin/memory_recall_bench/score_cost.rs
use super::judge::JUDGE_SYSTEM;
use super::llm_prompts::{LLM_SCORED_SYSTEM, parse_scored_response};
use super::metrics_run::MetricsRun;
use super::retrievers::{dense_retrieve, focus_query, rrf};
use super::score_cost::{ScoreCache, ScoreMap, TurnCost, llm_cost_per_turn};
use super::{ExtractionJob, RecallResultRow, bench_root};
use anyhow::{Context, Result};
use jcode::embedding;
use jcode::memory_rerank::{build_rerank_prompt, parse_rerank_response};
use std::collections::HashMap;

/// Score the pool of every judged query, or replay the saved scores. Configs
/// without scoring keep `llm_cost` from the rerank stage.
pub(super) fn score_judged_queries(
    run: &MetricsRun,
    llm_cost: TurnCost,
) -> Result<(ScoreMap, Option<TurnCost>)> {
    let config = run.config.as_str();
    // ---- Confidence-scored rerank (llm_scored / llm_scored_cached) ----
    // `llm_scored` asks the model for a 0-100 usefulness score per candidate and
    // caches the full score map. `llm_scored_cached` replays that cache so a
    // --score_threshold sweep is free. Selection at scoring time: keep candidates
    // with score >= score_threshold (dynamic count incl. 0), capped at gate_max.
    let score_candidates = |query: &str| -> Result<Vec<(String, String)>> {
        let q_emb = embedding::embed(query)?;
        let dense = dense_retrieve(&q_emb, &run.corpus, 0.0, run.rerank_pool, false);
        let lex = run.bm25.search(query, run.rerank_pool);
        Ok(rrf(&[dense, lex], 60.0, run.rerank_pool)
            .into_iter()
            .map(|(id, _)| {
                let content = run.content_by_id.get(&id).cloned().unwrap_or_default();
                (id, content)
            })
            .collect())
    };
    let model = run
        .opts
        .get("model")
        .cloned()
        .unwrap_or_else(|| "claude-sonnet-4-6".to_string());
    let backend = run.opts.get("backend").cloned().unwrap_or_else(|| {
        if model.starts_with("gpt") || model.starts_with("o1") || model.starts_with("o3") {
            "openai".into()
        } else {
            "claude".into()
        }
    });
    let score_run = if config == "llm_scored" {
        let concurrency: usize = run
            .opts
            .get("concurrency")
            .and_then(|s| s.parse().ok())
            .unwrap_or(8);
        let mut jobs: Vec<ExtractionJob> = Vec::new();
        for q in &run.queries {
            if run.gold.get(&q.qid).is_none_or(|rel| rel.is_empty()) {
                continue;
            }
            let cands = score_candidates(&q.query)?;
            jobs.push((q.qid.clone(), focus_query(&q.query), cands));
        }
        eprintln!(
            "llm_scored: scoring {} queries (pool={}) with {} (concurrency {})",
            jobs.len(),
            run.rerank_pool,
            model,
            concurrency
        );
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()?;
        let raw: Vec<RecallResultRow> = rt.block_on(async {
            use futures::stream::{self, StreamExt};
            stream::iter(jobs)
                .map(|(qid, query, cands)| {
                    let model = model.clone();
                    let backend = backend.clone();
                    async move {
                        let sidecar = if backend == "openai" {
                            jcode::sidecar::Sidecar::with_openai_model(&model, None)
                        } else {
                            jcode::sidecar::Sidecar::with_claude_model(&model)
                        };
                        let n = cands.len();
                        let prompt = build_rerank_prompt(&query, &cands);
                        let prompt_chars = LLM_SCORED_SYSTEM.len() + prompt.len();
                        let mut scored: Vec<(String, f32)> = Vec::new();
                        let mut out_chars = 0usize;
                        for attempt in 0..2 {
                            match sidecar.complete(LLM_SCORED_SYSTEM, &prompt).await {
                                Ok(resp) => {
                                    out_chars = resp.len();
                                    scored = parse_scored_response(&resp, n)
                                        .into_iter()
                                        .map(|(i, s)| (cands[i].0.clone(), s))
                                        .collect();
                                    break;
                                }
                                Err(e) => {
                                    if attempt == 1 {
                                        eprintln!("llm_scored failed for {qid}: {e}");
                                    } else {
                                        tokio::time::sleep(std::time::Duration::from_millis(500))
                                            .await;
                                    }
                                }
                            }
                        }
                        (qid, scored, prompt_chars, out_chars)
                    }
                })
                .buffer_unordered(concurrency)
                .collect::<Vec<_>>()
                .await
        });
        Some((raw, 1))
    } else if config == "llm_ensemble" {
        // ENSEMBLE voting: run the gold-judge selector `--ensemble=N` times per
        // query (independent samples) and record each candidate's vote count
        // (0..N) as its score. Keeping only high-vote candidates removes single-
        // judge noise -> higher precision. Cached to llm_score_map.json, so
        // `llm_scored_cached --score_threshold=K` sweeps the vote bar K for free.
        let n_ens: usize = run
            .opts
            .get("ensemble")
            .and_then(|s| s.parse().ok())
            .unwrap_or(3);
        let concurrency: usize = run
            .opts
            .get("concurrency")
            .and_then(|s| s.parse().ok())
            .unwrap_or(8);
        let qv = run
            .opts
            .get("query_view")
            .cloned()
            .unwrap_or_else(|| "focused".into());
        let all_queries = run
            .opts
            .get("all_queries")
            .map(|s| s == "1" || s == "true")
            .unwrap_or(false);
        let mut jobs: Vec<ExtractionJob> = Vec::new();
        for q in &run.queries {
            match run.gold.get(&q.qid) {
                Some(rel) if !rel.is_empty() => {}
                // Empty-gold (should inject nothing): include only with --all_queries,
                // so we can measure the LLM's clean-rate on no-memory-needed turns.
                _ if all_queries => {}
                _ => continue,
            }
            let cands = score_candidates(&q.query)?;
            let rq = if qv == "full" {
                q.query.clone()
            } else {
                focus_query(&q.query)
            };
            jobs.push((q.qid.clone(), rq, cands));
        }
        eprintln!(
            "llm_ensemble: {} queries x {} votes (pool={}) with {} (concurrency {})",
            jobs.len(),
            n_ens,
            run.rerank_pool,
            model,
            concurrency
        );
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()?;
        let raw: Vec<RecallResultRow> = rt.block_on(async {
            use futures::stream::{self, StreamExt};
            stream::iter(jobs)
                .map(|(qid, query, cands)| {
                    let model = model.clone();
                    let backend = backend.clone();
                    async move {
                        let n = cands.len();
                        let prompt = build_rerank_prompt(&query, &cands);
                        let prompt_chars = (JUDGE_SYSTEM.len() + prompt.len()) * n_ens;
                        let mut votes: HashMap<usize, usize> = HashMap::new();
                        let mut out_chars = 0usize;
                        for _ in 0..n_ens {
                            let sidecar = if backend == "openai" {
                                jcode::sidecar::Sidecar::with_openai_model(&model, None)
                            } else {
                                jcode::sidecar::Sidecar::with_claude_model(&model)
                            };
                            for attempt in 0..2 {
                                match sidecar.complete(JUDGE_SYSTEM, &prompt).await {
                                    Ok(resp) => {
                                        out_chars += resp.len();
                                        for i in parse_rerank_response(&resp, n) {
                                            *votes.entry(i).or_insert(0) += 1;
                                        }
                                        break;
                                    }
                                    Err(e) => {
                                        if attempt == 1 {
                                            eprintln!("llm_ensemble failed for {qid}: {e}");
                                        } else {
                                            tokio::time::sleep(std::time::Duration::from_millis(
                                                500,
                                            ))
                                            .await;
                                        }
                                    }
                                }
                            }
                        }
                        let scored: Vec<(String, f32)> = votes
                            .into_iter()
                            .map(|(i, v)| (cands[i].0.clone(), v as f32))
                            .collect();
                        (qid, scored, prompt_chars, out_chars)
                    }
                })
                .buffer_unordered(concurrency)
                .collect::<Vec<_>>()
                .await
        });
        Some((raw, n_ens))
    } else {
        None
    };
    let root = bench_root();
    std::fs::create_dir_all(root.join("results"))?;
    let score_path = root.join("results/llm_score_map.json");
    let scores = if let Some((raw, samples)) = score_run {
        let prompt = raw.iter().map(|(_, _, p, _)| *p).sum();
        let output = raw.iter().map(|(_, _, _, o)| *o).sum();
        let cost_per_turn = llm_cost_per_turn(raw.len(), samples, prompt, output);
        eprintln!(
            "{config}: {} queries | {} calls/turn | avg prompt ~{} tok, avg output ~{} tok",
            raw.len(),
            cost_per_turn.0,
            cost_per_turn.1,
            cost_per_turn.2
        );
        let cache = ScoreCache::Measured {
            scores: raw.into_iter().map(|(q, s, _, _)| (q, s)).collect(),
            cost_per_turn,
        };
        std::fs::write(&score_path, serde_json::to_vec(&cache)?)?;
        cache.into_parts()
    } else if config == "llm_scored_cached" {
        let bytes = std::fs::read(&score_path)
            .with_context(|| format!("cannot read score cache {}", score_path.display()))?;
        serde_json::from_slice::<ScoreCache>(&bytes)?.into_parts()
    } else {
        (HashMap::new(), Some(llm_cost))
    };
    Ok(scores)
}

// Purpose: Rerank every judged query with a model or replay a saved result.
// Invariants: Prompt and parser are shared with production.
// Outbound module/file tree:
// src/bin/memory_recall_bench/llm_rerank.rs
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
use super::llm_prompts::{
    LLM_RERANK_STRICT_SYSTEM, LLM_SYNTH_SYSTEM, build_synth_prompt, parse_synth_response,
};
use super::metrics_run::MetricsRun;
use super::retrievers::{dense_retrieve, focus_query, rrf};
use super::score_cost::{TurnCost, llm_cost_per_turn};
use super::{ExtractionJob, bench_root};
use anyhow::{Context, Result};
use jcode::embedding;
use std::collections::HashMap;

// ---- Listwise LLM reranker (recall-5, Mode-2) ----------------------------
//
// The prompt/parse/rerank logic lives in the shared `jcode::memory_rerank`
// module so the benchmark and the live memory agent use ONE implementation
// (bench == prod). This file only orchestrates running it over the gold set.
use jcode::memory_rerank::{LLM_RERANK_SYSTEM, build_rerank_prompt, parse_rerank_response};

/// Rerank the pool of every judged query, or replay a saved map. Returns
/// qid -> ranked ids and the cost per turn.
pub(super) fn rerank_judged_queries(
    run: &MetricsRun,
) -> Result<(HashMap<String, Vec<String>>, TurnCost)> {
    let config = run.config.as_str();
    let mut llm_cost = (0, 0, 0);
    // For `llm_rerank`: pre-compute a listwise LLM reranking of the hybrid
    // top-N pool for every judged query (concurrently), cached qid -> ranked
    // ids, so the sync scoring loop just looks it up. Reuses the Sidecar judge
    // plumbing (Claude / OpenAI OAuth) + focused query.
    let llm_rerank_map: HashMap<String, Vec<String>> = if config == "llm_rerank"
        || config == "llm_rerank_padded"
        || config == "llm_strict"
        || config == "llm_judge"
        || config == "llm_synth"
    {
        // `llm_rerank` = precision mode (inject only model-kept ids).
        // `llm_rerank_padded` = emulate the OLD buggy prod path: append the
        //   model-omitted candidates in hybrid order then pad to top-k, so we can
        //   quantify the precision the relevant-only fix recovers.
        // `llm_synth` = the fork SYNTHESIZES an injection note from the pool and
        //   cites which candidates it used; we score on the cited `used` ids and
        //   save the notes to results/synth_notes.jsonl for quality/faithfulness
        //   review.
        let padded = config == "llm_rerank_padded";
        let synth = config == "llm_synth";
        let strict = config == "llm_strict";
        let judge_sel = config == "llm_judge";
        let model = run
            .opts
            .get("model")
            .cloned()
            .unwrap_or_else(|| "claude-sonnet-4-6".to_string());
        let backend = run.opts.get("backend").cloned().unwrap_or_else(|| {
            if model.starts_with("gpt") || model.starts_with("o1") || model.starts_with("o3") {
                "openai".to_string()
            } else {
                "claude".to_string()
            }
        });
        let reasoning = run
            .opts
            .get("reasoning")
            .cloned()
            .unwrap_or_else(|| "none".to_string());
        let concurrency: usize = run
            .opts
            .get("concurrency")
            .and_then(|s| s.parse().ok())
            .unwrap_or(8);
        // Query view: "focused" (default, what we ship) or "full" (raw transcript
        // window, models the fork-the-judge-off-warm-transcript / prefix-cache idea).
        let query_view = run
            .opts
            .get("query_view")
            .cloned()
            .unwrap_or_else(|| "focused".to_string());

        // Build (qid, focused_query, pool_candidates) for judged queries only.
        let mut jobs: Vec<ExtractionJob> = Vec::new();
        for q in &run.queries {
            let Some(rel) = run.gold.get(&q.qid) else {
                continue;
            };
            if rel.is_empty() {
                continue;
            }
            let q_emb = embedding::embed(&q.query)?;
            let dense = dense_retrieve(&q_emb, &run.corpus, 0.0, run.rerank_pool, false);
            let lex = run.bm25.search(&q.query, run.rerank_pool);
            let pool = rrf(&[dense, lex], 60.0, run.rerank_pool);
            let cands: Vec<(String, String)> = pool
                .into_iter()
                .map(|(id, _)| {
                    (
                        id.clone(),
                        run.content_by_id.get(&id).cloned().unwrap_or_default(),
                    )
                })
                .collect();
            // Query view fed to the reranker:
            //   focused (default) = noise-stripped latest-user intent (what we ship);
            //   full = the raw transcript window (models the cache/fork prefix; tests
            //     whether feeding the noisy window as the query costs accuracy);
            //   prefix_suffix = full transcript THEN the focused intent appended as a
            //     suffix - models the cache-friendly fork done right: transcript is the
            //     shared (cacheable) prefix, but the model is told to focus on the
            //     latest request at the end. Tests if that recovers quality.
            let rq = match query_view.as_str() {
                "full" => q.query.clone(),
                "prefix_suffix" => {
                    let focused = focus_query(&q.query);
                    format!(
                        "{}\n\n=== LATEST REQUEST (focus your ranking on THIS) ===\n{}",
                        q.query, focused
                    )
                }
                _ => focus_query(&q.query),
            };
            jobs.push((q.qid.clone(), rq, cands));
        }
        eprintln!(
            "llm_rerank: reranking {} queries (pool={}) with {} backend={} (concurrency {})",
            jobs.len(),
            run.rerank_pool,
            model,
            backend,
            concurrency
        );

        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()?;
        let queries = jobs.len();
        let raw: Vec<(String, Vec<String>, String, usize, usize)> = rt.block_on(async {
            use futures::stream::{self, StreamExt};
            stream::iter(jobs)
                .map(|(qid, query, cands)| {
                    let model = model.clone();
                    let backend = backend.clone();
                    let reasoning = reasoning.clone();
                    async move {
                        let sidecar = if backend == "openai" {
                            let eff = if reasoning == "default" {
                                None
                            } else {
                                Some(reasoning)
                            };
                            jcode::sidecar::Sidecar::with_openai_model(&model, eff)
                        } else {
                            jcode::sidecar::Sidecar::with_claude_model(&model)
                        };
                        let n = cands.len();
                        // Prompt + system for cost accounting (char proxy for tokens).
                        let (system, prompt) = if synth {
                            (LLM_SYNTH_SYSTEM, build_synth_prompt(&query, &cands))
                        } else if strict {
                            (
                                LLM_RERANK_STRICT_SYSTEM,
                                build_rerank_prompt(&query, &cands),
                            )
                        } else if judge_sel {
                            // Use the EXACT gold-judge prompt as the selector: the
                            // gold labels were produced by this judge, so this is
                            // the precision ceiling for an LLM selector (it agrees
                            // with the labeler by construction up to sampling noise).
                            (JUDGE_SYSTEM, build_rerank_prompt(&query, &cands))
                        } else {
                            (LLM_RERANK_SYSTEM, build_rerank_prompt(&query, &cands))
                        };
                        let prompt_chars = system.len() + prompt.len();
                        let mut ranked_ids: Vec<String> = Vec::new();
                        let mut note = String::new();
                        let mut answered = false;
                        let mut out_chars = 0usize;
                        for attempt in 0..2 {
                            match sidecar.complete(system, &prompt).await {
                                Ok(resp) => {
                                    answered = true;
                                    out_chars = resp.len();
                                    if synth {
                                        let (used, n_text) = parse_synth_response(&resp, n);
                                        ranked_ids =
                                            used.iter().map(|&i| cands[i].0.clone()).collect();
                                        note = n_text;
                                    } else {
                                        let kept = parse_rerank_response(&resp, n);
                                        let kept_set: std::collections::HashSet<usize> =
                                            kept.iter().copied().collect();
                                        ranked_ids =
                                            kept.iter().map(|&i| cands[i].0.clone()).collect();
                                        if padded {
                                            for (i, (id, _)) in cands.iter().enumerate() {
                                                if !kept_set.contains(&i) {
                                                    ranked_ids.push(id.clone());
                                                }
                                            }
                                        }
                                    }
                                    break;
                                }
                                Err(e) => {
                                    if attempt == 1 {
                                        eprintln!("llm_rerank failed for {qid}: {e}");
                                    } else {
                                        tokio::time::sleep(std::time::Duration::from_millis(500))
                                            .await;
                                    }
                                }
                            }
                        }
                        // A failed query is left out, not saved as "nothing kept".
                        answered.then_some((qid, ranked_ids, note, prompt_chars, out_chars))
                    }
                })
                .buffer_unordered(concurrency)
                .filter_map(futures::future::ready)
                .collect::<Vec<_>>()
                .await
        });
        anyhow::ensure!(
            queries == 0 || !raw.is_empty(),
            "every {config} model call failed"
        );

        // For synth: save the notes + cost proxy for human review, and report
        // average prompt/output sizes (the real lever is cost/latency, not the
        // circular recall score).
        if synth {
            let notes_path = bench_root().join("results/synth_notes.jsonl");
            let mut out = String::new();
            let mut total_prompt = 0usize;
            let mut total_note = 0usize;
            for (qid, used, note, pchars, _) in &raw {
                total_prompt += *pchars;
                total_note += note.len();
                out.push_str(
                    &serde_json::to_string(&serde_json::json!({
                        "qid": qid,
                        "used": used,
                        "note": note,
                        "prompt_chars": pchars,
                        "note_chars": note.len(),
                    }))
                    .unwrap_or_default(),
                );
                out.push('\n');
            }
            let _ = std::fs::write(&notes_path, out);
            let nq = raw.len().max(1);
            eprintln!(
                "llm_synth: {} notes -> {} | avg prompt ~{} chars (~{} tok), avg note ~{} chars (~{} tok)",
                raw.len(),
                notes_path.display(),
                total_prompt / nq,
                total_prompt / nq / 4,
                total_note / nq,
                total_note / nq / 4,
            );
        }

        // Cost accounting (1 LLM call per judged query). Char proxy / 4 ~= tokens.
        {
            let total_prompt: usize = raw.iter().map(|(_, _, _, p, _)| *p).sum();
            let total_out: usize = raw.iter().map(|(_, _, _, _, o)| *o).sum();
            llm_cost = llm_cost_per_turn(raw.len(), 1, total_prompt, total_out);
            eprintln!(
                "{config}: {} LLM calls | avg prompt ~{} tok, avg output ~{} tok (1 call/turn)",
                raw.len(),
                llm_cost.1,
                llm_cost.2,
            );
        }

        raw.into_iter()
            .map(|(qid, ids, _, _, _)| (qid, ids))
            .collect()
    } else if config == "llm_cached" {
        // Replay a previously-saved llm_rerank map (results/llm_rerank_map.json)
        // so cap/gate sweeps are free (no LLM calls). Written by any llm_* run.
        let path = bench_root().join("results/llm_rerank_map.json");
        let txt = std::fs::read_to_string(&path).with_context(|| {
            format!(
                "no cached map at {} (run an llm_* config first)",
                path.display()
            )
        })?;
        serde_json::from_str(&txt)?
    } else {
        HashMap::new()
    };
    // Persist the freshly-computed map for cheap replay via config=llm_cached.
    if !llm_rerank_map.is_empty() && config != "llm_cached" {
        let path = bench_root().join("results/llm_rerank_map.json");
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(&path, serde_json::to_string(&llm_rerank_map)?);
    }

    Ok((llm_rerank_map, llm_cost))
}

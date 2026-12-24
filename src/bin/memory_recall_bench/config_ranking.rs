// Purpose: Rank memories for one query with the selected config.
// Invariants: Gold labels are read by the oracle configs only.
// Outbound module/file tree:
// src/bin/memory_recall_bench/config_ranking.rs
// ├── crates/jcode-base/src/embedding.rs
// ├── crates/jcode-base/src/embedding_backend.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// ├── src/bin/memory_recall_bench/embedding_backends.rs
// ├── src/bin/memory_recall_bench/metrics_run.rs
// ├── src/bin/memory_recall_bench/query_replay.rs
// ├── src/bin/memory_recall_bench/retrievers.rs
// └── src/bin/memory_recall_bench/score_cost.rs
use super::embedding_backends::Backends;
use super::metrics_run::MetricsRun;
use super::query_replay::QueryRecord;
use super::retrievers::{
    EMBEDDING_MAX_HITS, EMBEDDING_SIMILARITY_THRESHOLD, alt_dense_rank, dense_retrieve,
    dynamic_gate_abs, focus_query, memory_prior, rrf,
};
use super::score_cost::ScoreMap;
use anyhow::Result;
use jcode::embedding;
use std::collections::{HashMap, HashSet};

/// Rank memory ids for one judged query with the selected config. `rel` is the
/// gold set and is read by the oracle configs only.
pub(super) fn rank_query(
    run: &MetricsRun,
    backends: &Backends,
    llm_rerank_map: &HashMap<String, Vec<String>>,
    llm_score_map: &ScoreMap,
    q: &QueryRecord,
    rel: &[String],
) -> Result<Vec<String>> {
    let config = run.config.as_str();
    let query_prefix = &backends.query_prefix;
    let q_emb = embedding::embed(&q.query)?;
    let focused = focus_query(&q.query);
    let q_emb_focused = embedding::embed(&focused)?;
    let q_emb_alt = backends.alt_embedder.as_ref().map(|emb| {
        emb.embed(&format!("{query_prefix}{}", q.query))
            .unwrap_or_default()
    });
    let q_emb_openai = backends.openai_backend.as_ref().map(|b| {
        use jcode::embedding_backend::EmbeddingBackend;
        b.embed_query(&q.query)
            .expect("OpenAI query embedding failed")
    });

    let ranked: Vec<String> = match config {
        "baseline" => dense_retrieve(
            &q_emb,
            &run.corpus,
            EMBEDDING_SIMILARITY_THRESHOLD,
            EMBEDDING_MAX_HITS,
            true,
        )
        .into_iter()
        .map(|(id, _)| id)
        .collect(),
        "dense_nogap" => dense_retrieve(
            &q_emb,
            &run.corpus,
            EMBEDDING_SIMILARITY_THRESHOLD,
            EMBEDDING_MAX_HITS,
            false,
        )
        .into_iter()
        .map(|(id, _)| id)
        .collect(),
        "dense_t0" => dense_retrieve(&q_emb, &run.corpus, 0.0, EMBEDDING_MAX_HITS, false)
            .into_iter()
            .map(|(id, _)| id)
            .collect(),
        "dense_t35" => dense_retrieve(&q_emb, &run.corpus, 0.35, EMBEDDING_MAX_HITS, false)
            .into_iter()
            .map(|(id, _)| id)
            .collect(),
        "bm25" => run
            .bm25
            .search(&q.query, EMBEDDING_MAX_HITS)
            .into_iter()
            .map(|(id, _)| id)
            .collect(),
        "hybrid" => {
            let dense = dense_retrieve(&q_emb, &run.corpus, 0.0, 50, false);
            let lex = run.bm25.search(&q.query, 50);
            rrf(&[dense, lex], 60.0, EMBEDDING_MAX_HITS)
                .into_iter()
                .map(|(id, _)| id)
                .collect()
        }
        "ce_rerank" => {
            // recall-5: hybrid top-N candidate pool, reranked by a local
            // cross-encoder (--reranker=<dir>). The empirical counterpart to
            // oracle_rerank.
            let ce = backends
                .ce_reranker
                .as_ref()
                .expect("--reranker required for ce_rerank");
            let dense = dense_retrieve(&q_emb, &run.corpus, 0.0, run.rerank_pool, false);
            let lex = run.bm25.search(&q.query, run.rerank_pool);
            let pool = rrf(&[dense, lex], 60.0, run.rerank_pool);
            let cands: Vec<(String, String)> = pool
                .into_iter()
                .map(|(id, _)| {
                    let text = run.content_by_id.get(&id).cloned().unwrap_or_default();
                    (id, text)
                })
                .collect();
            ce.rerank(&q.query, &cands)?
                .into_iter()
                .take(EMBEDDING_MAX_HITS)
                .map(|(id, _)| id)
                .collect()
        }
        "ce_rerank_focused" => {
            // Same as ce_rerank but feed the cross-encoder the FOCUSED query
            // (boilerplate/tool-output stripped, latest user intent) since
            // cross-encoders are trained on short clean queries.
            let ce = backends
                .ce_reranker
                .as_ref()
                .expect("--reranker required for ce_rerank_focused");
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
            // Use just the most recent user line as the rerank query.
            let rq = focus_query(&q.query);
            let rq = rq.lines().next().unwrap_or(&rq);
            ce.rerank(rq, &cands)?
                .into_iter()
                .take(EMBEDDING_MAX_HITS)
                .map(|(id, _)| id)
                .collect()
        }
        "oracle_rerank" => {
            // CEILING (fixed-k): take the hybrid top-N candidate POOL, then
            // perfectly reorder it using gold (oracle), padded to top-N. Kept
            // for backwards comparison; precision is capped because it pads
            // irrelevant filler up to N even when only 1-2 are relevant.
            let dense = dense_retrieve(&q_emb, &run.corpus, 0.0, 50, false);
            let lex = run.bm25.search(&q.query, 50);
            let pool = rrf(&[dense, lex], 60.0, 50);
            let rel_set: HashSet<&String> = rel.iter().collect();
            let mut ids: Vec<String> = pool.into_iter().map(|(id, _)| id).collect();
            // Stable sort: relevant candidates first, original order otherwise.
            ids.sort_by_key(|id| !rel_set.contains(id));
            ids.into_iter().take(EMBEDDING_MAX_HITS).collect()
        }
        "oracle_dyn" => {
            // TRUE CEILING (dynamic-k): inject EXACTLY the relevant memories
            // present in the hybrid pool, nothing else. This is the oracle for
            // DYNAMIC injection: a perfect system injects the relevant set and
            // 0 irrelevant items, so precision == recall == 1.0 whenever the
            // pool contains all gold (and the only loss is retrieval misses,
            // not padding). Demonstrates the precision headroom that fixed
            // top-k structurally throws away.
            let dense = dense_retrieve(&q_emb, &run.corpus, 0.0, 50, false);
            let lex = run.bm25.search(&q.query, 50);
            let pool = rrf(&[dense, lex], 60.0, 50);
            let rel_set: HashSet<&String> = rel.iter().collect();
            pool.into_iter()
                .map(|(id, _)| id)
                .filter(|id| rel_set.contains(id))
                .collect()
        }
        "hybrid_dyn" => {
            // Hybrid retrieval + DYNAMIC variable-k gate (no LLM). Injects a
            // per-query count (incl. 0/1) by cutting the ranked list at a score
            // floor / cliff relative to the top score. The shippable no-sidecar
            // precision improvement. Tune via --gate_floor/--gate_drop/--gate_max.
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
        "llm_rerank" | "llm_rerank_padded" | "llm_strict" | "llm_judge" | "llm_synth"
        | "llm_cached" => {
            // recall-5 Mode-2: listwise LLM rerank of the hybrid top-N pool,
            // precomputed into llm_rerank_map above. `llm_rerank` is precision
            // mode (relevant-only); `llm_rerank_padded` emulates the old buggy
            // prod path (pad to 5 with model-omitted candidates).
            llm_rerank_map
                .get(&q.qid)
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .take(run.gate_max.min(EMBEDDING_MAX_HITS))
                .collect()
        }
        "llm_scored" | "llm_scored_cached" | "llm_ensemble" => {
            // Threshold the cached per-candidate scores: keep score >=
            // score_threshold, best-first, capped at gate_max. Dynamic count
            // (incl. 0). Raising --score_threshold trades recall for precision.
            let mut scored = llm_score_map.get(&q.qid).cloned().unwrap_or_default();
            scored.sort_by(|a, b| b.1.total_cmp(&a.1));
            scored
                .into_iter()
                .filter(|(_, s)| *s >= run.score_threshold)
                .take(run.gate_max)
                .map(|(id, _)| id)
                .collect()
        }
        "hybrid_priors" => {
            let dense = dense_retrieve(&q_emb, &run.corpus, 0.0, 50, false);
            let lex = run.bm25.search(&q.query, 50);
            let fused = rrf(&[dense, lex], 60.0, 50);
            // Multiply fused RRF score by a gentle prior derived from
            // confidence / strength / recency. Priors only re-order within
            // the already-retrieved set; they never add/remove candidates.
            let prior: HashMap<&String, f32> = run
                .corpus
                .active()
                .map(|m| (&m.id, memory_prior(m)))
                .collect();
            let mut adj: Vec<(String, f32)> = fused
                .into_iter()
                .map(|(id, s)| {
                    let p = prior.get(&id).copied().unwrap_or(1.0);
                    (id, s * p)
                })
                .collect();
            adj.sort_by(|a, b| b.1.total_cmp(&a.1));
            adj.into_iter()
                .take(EMBEDDING_MAX_HITS)
                .map(|(id, _)| id)
                .collect()
        }
        "hybrid_focused" => {
            let dense = dense_retrieve(&q_emb_focused, &run.corpus, 0.0, 50, false);
            let lex = run.bm25.search(&focused, 50);
            rrf(&[dense, lex], 60.0, EMBEDDING_MAX_HITS)
                .into_iter()
                .map(|(id, _)| id)
                .collect()
        }
        "hybrid_expand" => {
            // Hybrid base ranking, then 1-hop graph expansion: each base hit
            // contributes its graph neighbors with a decayed score, fused in.
            let dense = dense_retrieve(&q_emb, &run.corpus, 0.0, 50, false);
            let lex = run.bm25.search(&q.query, 50);
            let base = rrf(&[dense, lex], 60.0, 50);
            let mut scored: HashMap<String, f32> = base.iter().cloned().collect();
            // Expansion: add neighbors of the top base hits with 0.5 decay.
            for (id, score) in base.iter().take(10) {
                if let Some(neighbors) = run.corpus.expand_edges.get(id) {
                    for nb in neighbors {
                        let add = *score * 0.5;
                        scored
                            .entry(nb.clone())
                            .and_modify(|s| *s = s.max(add))
                            .or_insert(add);
                    }
                }
            }
            let mut v: Vec<(String, f32)> = scored.into_iter().collect();
            v.sort_by(|a, b| b.1.total_cmp(&a.1));
            v.into_iter()
                .take(EMBEDDING_MAX_HITS)
                .map(|(id, _)| id)
                .collect()
        }
        "bge_dense" => {
            let qe = q_emb_alt
                .as_ref()
                .expect("--embedder required for bge_dense");
            alt_dense_rank(qe, &backends.alt_corpus_emb, EMBEDDING_MAX_HITS)
                .into_iter()
                .map(|(id, _)| id)
                .collect()
        }
        "bge_hybrid" => {
            let qe = q_emb_alt
                .as_ref()
                .expect("--embedder required for bge_hybrid");
            let dense = alt_dense_rank(qe, &backends.alt_corpus_emb, 50);
            let lex = run.bm25.search(&q.query, 50);
            rrf(&[dense, lex], 60.0, EMBEDDING_MAX_HITS)
                .into_iter()
                .map(|(id, _)| id)
                .collect()
        }
        "openai_dense" => {
            // Pure dense retrieval using OpenAI embeddings (top-k cosine).
            let qe = q_emb_openai
                .as_ref()
                .expect("openai_dense requires the OpenAI backend");
            alt_dense_rank(qe, &backends.openai_corpus_emb, EMBEDDING_MAX_HITS)
                .into_iter()
                .map(|(id, _)| id)
                .collect()
        }
        "openai_hybrid" => {
            // Hybrid: OpenAI dense + BM25 lexical fused with RRF (mirrors the
            // shipped find_similar_hybrid fusion, just with OpenAI vectors).
            let qe = q_emb_openai
                .as_ref()
                .expect("openai_hybrid requires the OpenAI backend");
            let dense = alt_dense_rank(qe, &backends.openai_corpus_emb, 50);
            let lex = run.bm25.search(&q.query, 50);
            rrf(&[dense, lex], 60.0, EMBEDDING_MAX_HITS)
                .into_iter()
                .map(|(id, _)| id)
                .collect()
        }
        "prod_hybrid" => {
            // Validate the ACTUAL shipped production method end-to-end.
            backends
                .prod_mgr
                .as_ref()
                .expect("prod manager")
                .find_similar_hybrid(&q.query, &q_emb, EMBEDDING_MAX_HITS)?
                .into_iter()
                .map(|(e, _)| e.id)
                .collect()
        }
        other => anyhow::bail!("unknown config: {other}"),
    };
    Ok(ranked)
}

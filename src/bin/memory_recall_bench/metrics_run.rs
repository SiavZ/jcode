// Purpose: Hold the corpus, queries, gold labels and options that every metrics stage reads.
// Invariants: Loaded once per run; stages read it and do not change it.
// Outbound module/file tree:
// src/bin/memory_recall_bench/metrics_run.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// ├── src/bin/memory_recall_bench.rs
// ├── src/bin/memory_recall_bench/corpus.rs
// ├── src/bin/memory_recall_bench/judge.rs
// ├── src/bin/memory_recall_bench/query_replay.rs
// └── src/bin/memory_recall_bench/retrievers.rs
use super::corpus::Corpus;
use super::judge::read_gold;
use super::query_replay::{QueryRecord, read_queries};
use super::retrievers::Bm25;
use super::{bench_root, parse_kv};
use anyhow::Result;
use std::collections::HashMap;
use std::path::Path;

/// Inputs and tunables shared by every stage of one `metrics` run.
pub(super) struct MetricsRun {
    pub(super) opts: HashMap<String, String>,
    pub(super) graph_file: String,
    pub(super) config: String,
    pub(super) corpus: Corpus,
    pub(super) bm25: Bm25,
    pub(super) queries: Vec<QueryRecord>,
    pub(super) gold: HashMap<String, Vec<String>>,
    pub(super) rerank_pool: usize,
    pub(super) gate_floor: f32,
    pub(super) gate_drop: f32,
    pub(super) gate_max: usize,
    pub(super) gate_abs: f32,
    pub(super) content_by_id: HashMap<String, String>,
    pub(super) score_threshold: f32,
}

impl MetricsRun {
    pub(super) fn load(args: &[String]) -> Result<MetricsRun> {
        let opts = parse_kv(args);
        let graph_file = opts.get("corpus").cloned().unwrap_or_else(|| {
            bench_root()
                .join("corpus/projects/7fe469b5e6e471c1.json")
                .display()
                .to_string()
        });
        let config = opts
            .get("config")
            .cloned()
            .unwrap_or_else(|| "baseline".into());

        let corpus = Corpus::load_graph_file(Path::new(&graph_file))?;
        let bm25 = Bm25::build(&corpus);
        let queries = read_queries()?;
        let gold = read_gold()?;

        let rerank_pool: usize = opts
            .get("rerank_pool")
            .and_then(|s| s.parse().ok())
            .unwrap_or(50);
        // Dynamic variable-k gate tunables (used by *_dyn configs). These control how
        // many memories are injected PER QUERY instead of a fixed top-k.
        let gate_floor: f32 = opts
            .get("gate_floor")
            .and_then(|s| s.parse().ok())
            .unwrap_or(0.55);
        let gate_drop: f32 = opts
            .get("gate_drop")
            .and_then(|s| s.parse().ok())
            .unwrap_or(0.80);
        let gate_max: usize = opts
            .get("gate_max")
            .and_then(|s| s.parse().ok())
            .unwrap_or(5);
        // Absolute floor on the TOP hybrid score: if even the best candidate scores
        // below this, the no-LLM gate injects NOTHING. This is the zero-cost lever
        // for cutting bloat on no-memory turns (empty-gold). 0.0 = disabled (legacy).
        let gate_abs: f32 = opts
            .get("gate_abs")
            .and_then(|s| s.parse().ok())
            .unwrap_or(0.0);
        let content_by_id: HashMap<String, String> = corpus
            .active()
            .map(|m| (m.id.clone(), m.content.clone()))
            .collect();
        let score_threshold: f32 = opts
            .get("score_threshold")
            .and_then(|s| s.parse().ok())
            .unwrap_or(80.0);

        Ok(MetricsRun {
            opts,
            graph_file,
            config,
            corpus,
            bm25,
            queries,
            gold,
            rerank_pool,
            gate_floor,
            gate_drop,
            gate_max,
            gate_abs,
            content_by_id,
            score_threshold,
        })
    }
}

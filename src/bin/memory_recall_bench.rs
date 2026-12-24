// Purpose: Dispatch the benchmark subcommands and hold their shared paths and argument parser.
// Invariants: Benchmark data lives outside the repository.
// Outbound module/file tree:
// src/bin/memory_recall_bench.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// ├── src/bin/memory_recall_bench/candidate_pool.rs
// ├── src/bin/memory_recall_bench/config_ranking.rs
// ├── src/bin/memory_recall_bench/corpus.rs
// ├── src/bin/memory_recall_bench/diagnostics.rs
// ├── src/bin/memory_recall_bench/embedding_backends.rs
// ├── src/bin/memory_recall_bench/judge.rs
// ├── src/bin/memory_recall_bench/llm_prompts.rs
// ├── src/bin/memory_recall_bench/llm_rerank.rs
// ├── src/bin/memory_recall_bench/llm_scoring.rs
// ├── src/bin/memory_recall_bench/metrics.rs
// ├── src/bin/memory_recall_bench/metrics_run.rs
// ├── src/bin/memory_recall_bench/query_replay.rs
// ├── src/bin/memory_recall_bench/ranking_metrics.rs
// ├── src/bin/memory_recall_bench/retrievers.rs
// ├── src/bin/memory_recall_bench/score_cost.rs
// └── src/bin/memory_recall_bench/topic_gate.rs
//! Memory recall benchmark (Mode 1 / no-LLM).
//!
//! Faithful offline harness for measuring memory retrieval accuracy. Reuses the
//! REAL jcode retrieval primitives:
//!   - `jcode::memory_graph::MemoryGraph` deserialization (real on-disk graphs)
//!   - `jcode::embedding::embed` (real all-MiniLM-L6-v2 ONNX model)
//!   - `jcode::memory::format_context_for_relevance` (real live query window)
//!   - a faithful re-implementation of `score_and_filter` (cosine + gap filter)
//!
//! Privacy: all data lives OUTSIDE the repo (default `~/jcode-memory-bench`).
//! Nothing here writes into the repo tree.
//!
//! Subcommands:
//!   queries  - replay sessions -> emit per-turn query windows (labels/queries.jsonl)
//!   pool     - run retrievers over queries -> emit candidate pool (labels/pool.jsonl)
//!   metrics  - read cached gold labels -> emit recall@k/MRR/nDCG (results/*.json)
//!
//! `cargo run --profile selfdev --features dev-bins,embeddings --bin memory_recall_bench -- <subcmd> ...`

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use anyhow::Result;

#[path = "memory_recall_bench/candidate_pool.rs"]
mod candidate_pool;
#[path = "memory_recall_bench/config_ranking.rs"]
mod config_ranking;
#[path = "memory_recall_bench/corpus.rs"]
mod corpus;
#[path = "memory_recall_bench/diagnostics.rs"]
mod diagnostics;
#[path = "memory_recall_bench/embedding_backends.rs"]
mod embedding_backends;
#[path = "memory_recall_bench/judge.rs"]
mod judge;
#[path = "memory_recall_bench/llm_prompts.rs"]
mod llm_prompts;
#[path = "memory_recall_bench/llm_rerank.rs"]
mod llm_rerank;
#[path = "memory_recall_bench/llm_scoring.rs"]
mod llm_scoring;
#[path = "memory_recall_bench/metrics.rs"]
mod metrics;
#[path = "memory_recall_bench/metrics_run.rs"]
mod metrics_run;
#[path = "memory_recall_bench/query_replay.rs"]
mod query_replay;
/// Precision@k = fraction of the top-k SURFACED items that are relevant.
/// Denominator is min(k, results) so a config that returns fewer than k items is
/// not unfairly penalized for empty slots.
#[path = "memory_recall_bench/ranking_metrics.rs"]
mod ranking_metrics;
#[path = "memory_recall_bench/retrievers.rs"]
mod retrievers;
#[path = "memory_recall_bench/score_cost.rs"]
mod score_cost;
#[path = "memory_recall_bench/topic_gate.rs"]
mod topic_gate;

use candidate_pool::cmd_pool;
use diagnostics::{cmd_cosdiag, cmd_probe};
use judge::cmd_judge;
use metrics::cmd_metrics;
use query_replay::cmd_queries;
use topic_gate::cmd_gate;

fn bench_root() -> PathBuf {
    jcode_env::var("MEMORY_BENCH_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| dirs_home().join("jcode-memory-bench"))
}

fn dirs_home() -> PathBuf {
    jcode_env::var("HOME")
        .map(PathBuf::from)
        .unwrap_or_default()
}

/// A queued extraction job: (session id, transcript, expected (id, content) pairs).
type ExtractionJob = (String, String, Vec<(String, String)>);
/// A raw recall result row: (query, ranked candidates, prompt chars, output chars).
type RecallResultRow = (String, Vec<(String, f32)>, usize, usize);

fn parse_kv(args: &[String]) -> HashMap<String, String> {
    let mut m = HashMap::new();
    for a in args {
        if let Some(rest) = a.strip_prefix("--")
            && let Some((k, v)) = rest.split_once('=')
        {
            m.insert(k.to_string(), v.to_string());
        }
    }
    m
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cmd = args.first().cloned().unwrap_or_default();
    let rest = if args.len() > 1 { &args[1..] } else { &[] };
    match cmd.as_str() {
        "queries" => cmd_queries(rest),
        "pool" => cmd_pool(rest),
        "judge" => cmd_judge(rest),
        "metrics" => cmd_metrics(rest),
        "probe" => cmd_probe(rest),
        "gate" => cmd_gate(rest),
        "cosdiag" => cmd_cosdiag(rest),
        _ => {
            eprintln!(
                "usage: memory_recall_bench <queries|pool|metrics> [--key=value ...]\n\
                 \n\
                 queries  --corpus=PATH --sessions=DIR --max_sessions=N --per_session=N [--working_dir=DIR]\n\
                 pool     --corpus=PATH --pool_n=50\n\
                 metrics  --corpus=PATH --config=baseline|dense_nogap|bm25|hybrid\n\
                 \n\
                 Bench dir: {} (override with MEMORY_BENCH_DIR)",
                bench_root().display()
            );
            Ok(())
        }
    }
}

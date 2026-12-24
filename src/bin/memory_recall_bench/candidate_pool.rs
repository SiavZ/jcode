// Purpose: Collect the candidates of several retrievers for judging.
// Invariants: Memories from the origin session are excluded.
// Outbound module/file tree:
// src/bin/memory_recall_bench/candidate_pool.rs
// ├── crates/jcode-base/src/embedding.rs
// ├── external: anyhow [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── src/bin/memory_recall_bench.rs
// ├── src/bin/memory_recall_bench/corpus.rs
// ├── src/bin/memory_recall_bench/query_replay.rs
// └── src/bin/memory_recall_bench/retrievers.rs
use super::corpus::Corpus;
use super::query_replay::read_queries;
use super::retrievers::{Bm25, dense_retrieve, rrf};
use super::{bench_root, parse_kv};
use anyhow::Result;
use jcode::embedding;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::Path;

// ---------------- Pool generation ----------------

#[derive(Serialize, Deserialize)]
struct PoolRecord {
    qid: String,
    /// candidate memory id -> {content, retrievers that surfaced it}
    candidates: Vec<PoolCandidate>,
}

#[derive(Serialize, Deserialize)]
pub(super) struct PoolCandidate {
    pub(super) id: String,
    pub(super) content: String,
    #[serde(default)]
    pub(super) retrievers: Vec<String>,
}

pub(super) fn cmd_pool(args: &[String]) -> Result<()> {
    let opts = parse_kv(args);
    let graph_file = opts.get("corpus").cloned().unwrap_or_else(|| {
        bench_root()
            .join("corpus/projects/7fe469b5e6e471c1.json")
            .display()
            .to_string()
    });
    let pool_n: usize = opts
        .get("pool_n")
        .and_then(|s| s.parse().ok())
        .unwrap_or(50);

    let corpus = Corpus::load_graph_file(Path::new(&graph_file))?;
    let content_by_id: HashMap<String, String> = corpus
        .memories
        .iter()
        .map(|m| (m.id.clone(), m.content.clone()))
        .collect();
    let bm25 = Bm25::build(&corpus);

    let queries = read_queries()?;
    let out_path = bench_root().join("labels/pool.jsonl");
    if let Some(parent) = out_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut out = String::new();

    for q in &queries {
        let q_emb = embedding::embed(&q.query)?;
        // Multiple diverse retrievers widen the pool (reduces pooling bias).
        let dense = dense_retrieve(&q_emb, &corpus, 0.0, pool_n, false);
        let lexical = bm25.search(&q.query, pool_n);
        let fused = rrf(&[dense.clone(), lexical.clone()], 60.0, pool_n);

        let mut retrievers_by_id: HashMap<String, Vec<String>> = HashMap::new();
        for (id, _) in &dense {
            retrievers_by_id
                .entry(id.clone())
                .or_default()
                .push("dense".into());
        }
        for (id, _) in &lexical {
            retrievers_by_id
                .entry(id.clone())
                .or_default()
                .push("bm25".into());
        }
        for (id, _) in &fused {
            retrievers_by_id
                .entry(id.clone())
                .or_default()
                .push("rrf".into());
        }
        // Exclude origin-session memories to avoid extraction leakage.
        let origin: HashSet<&String> = q.origin_memory_ids.iter().collect();
        let candidates: Vec<PoolCandidate> = retrievers_by_id
            .into_iter()
            .filter(|(id, _)| !origin.contains(id))
            .map(|(id, retrievers)| PoolCandidate {
                content: content_by_id.get(&id).cloned().unwrap_or_default(),
                id,
                retrievers,
            })
            .collect();

        out.push_str(&serde_json::to_string(&PoolRecord {
            qid: q.qid.clone(),
            candidates,
        })?);
        out.push('\n');
    }

    std::fs::write(&out_path, out)?;
    println!(
        "Wrote pool for {} queries -> {}",
        queries.len(),
        out_path.display()
    );
    Ok(())
}

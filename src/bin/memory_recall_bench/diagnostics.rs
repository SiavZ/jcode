// Purpose: Print similarity values and the ranking for single queries.
// Invariants: Diagnostics write no result files.
// Outbound module/file tree:
// src/bin/memory_recall_bench/diagnostics.rs
// ├── crates/jcode-base/src/embedding.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// ├── src/bin/memory_recall_bench.rs
// ├── src/bin/memory_recall_bench/corpus.rs
// ├── src/bin/memory_recall_bench/judge.rs
// ├── src/bin/memory_recall_bench/query_replay.rs
// └── src/bin/memory_recall_bench/retrievers.rs
use super::corpus::Corpus;
use super::judge::read_gold;
use super::query_replay::read_queries;
use super::retrievers::dense_retrieve;
use super::{bench_root, parse_kv};
use anyhow::Result;
use jcode::embedding;
use std::path::Path;

pub(super) fn cmd_probe(args: &[String]) -> Result<()> {
    let opts = parse_kv(args);
    let dir = opts.get("embedder").cloned().expect("--embedder required");
    let qp = opts.get("query_prefix").cloned().unwrap_or_default();
    let pp = opts.get("passage_prefix").cloned().unwrap_or_default();
    let e = jcode::embedding::Embedder::load_from_dir(Path::new(&dir))?;
    let a = e.embed(&format!("{qp}cargo build profile"))?;
    let b = e.embed(&format!("{pp}The build uses cargo profile selfdev"))?;
    let c = e.embed(&format!("{pp}coffee brewing temperature guide"))?;
    let norm = |v: &[f32]| v.iter().map(|x| x * x).sum::<f32>().sqrt();
    let dot = |x: &[f32], y: &[f32]| x.iter().zip(y).map(|(p, q)| p * q).sum::<f32>();
    println!(
        "dim={} normA={:.4} normB={:.4} normC={:.4}",
        a.len(),
        norm(&a),
        norm(&b),
        norm(&c)
    );
    println!(
        "cos(query,relevant)={:.4} cos(query,unrelated)={:.4}",
        dot(&a, &b),
        dot(&a, &c)
    );
    println!("a[0..8]={:?}", &a[0..8.min(a.len())]);
    Ok(())
}

/// Diagnostic: does the RAW top-1 dense cosine (NOT RRF, which normalizes away
/// absolute magnitude) separate empty-gold queries (should inject nothing) from
/// non-empty ones? If so, a zero-cost cosine floor can cut no-memory-turn bloat.
/// Prints percentiles for each group so we can pick a floor.
pub(super) fn cmd_cosdiag(args: &[String]) -> Result<()> {
    let opts = parse_kv(args);
    let graph_file = opts.get("corpus").cloned().unwrap_or_else(|| {
        bench_root()
            .join("corpus/projects/7fe469b5e6e471c1.json")
            .display()
            .to_string()
    });
    let corpus = Corpus::load_graph_file(Path::new(&graph_file))?;
    let queries = read_queries()?;
    let gold = read_gold()?;

    let mut empty_top: Vec<f32> = Vec::new();
    let mut rel_top: Vec<f32> = Vec::new();
    for q in &queries {
        let Some(rel) = gold.get(&q.qid) else {
            continue;
        };
        let q_emb = embedding::embed(&q.query)?;
        let dense = dense_retrieve(&q_emb, &corpus, 0.0, 5, false);
        let top1 = dense.first().map(|(_, s)| *s).unwrap_or(0.0);
        if rel.is_empty() {
            empty_top.push(top1);
        } else {
            rel_top.push(top1);
        }
    }
    let pct = |v: &mut Vec<f32>, p: f32| -> f32 {
        if v.is_empty() {
            return f32::NAN;
        }
        v.sort_by(|a, b| a.total_cmp(b));
        let idx = ((v.len() as f32 - 1.0) * p).round() as usize;
        v[idx]
    };
    println!(
        "empty-gold (n={}) top1-cosine: p10={:.3} p25={:.3} p50={:.3} p75={:.3} p90={:.3} max={:.3}",
        empty_top.len(),
        pct(&mut empty_top, 0.10),
        pct(&mut empty_top, 0.25),
        pct(&mut empty_top, 0.50),
        pct(&mut empty_top, 0.75),
        pct(&mut empty_top, 0.90),
        empty_top.iter().cloned().fold(0.0_f32, f32::max),
    );
    println!(
        "relevant  (n={}) top1-cosine: p10={:.3} p25={:.3} p50={:.3} p75={:.3} p90={:.3} max={:.3}",
        rel_top.len(),
        pct(&mut rel_top, 0.10),
        pct(&mut rel_top, 0.25),
        pct(&mut rel_top, 0.50),
        pct(&mut rel_top, 0.75),
        pct(&mut rel_top, 0.90),
        rel_top.iter().cloned().fold(0.0_f32, f32::max),
    );
    // For a sweep of floors, show how many empty-gold turns go clean vs how many
    // relevant turns we would wrongly suppress (lose recall entirely).
    println!("\nfloor  empty_clean%  rel_kept%");
    for f in [0.30_f32, 0.35, 0.40, 0.45, 0.50, 0.55, 0.60, 0.65, 0.70] {
        let ec =
            empty_top.iter().filter(|&&s| s < f).count() as f32 / empty_top.len().max(1) as f32;
        let rk = rel_top.iter().filter(|&&s| s >= f).count() as f32 / rel_top.len().max(1) as f32;
        println!("{:.2}   {:.3}         {:.3}", f, ec, rk);
    }
    Ok(())
}

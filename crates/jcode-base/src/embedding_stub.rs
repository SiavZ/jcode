// Purpose: Expose unavailable inference and local vector operations in builds without embeddings.
// Invariants: Model requests return errors and cosine comparisons handle empty norms and dimension mismatch.
// Outbound module/file tree:
// crates/jcode-base/src/embedding_stub.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/runtime_memory_log.rs
// ├── crates/jcode-memory-types/src/ranking.rs
// ├── external: anyhow [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/embedding_stub.rs
// ├── crates/jcode-app-core/src/server/debug_server_state/commands.rs
// ├── crates/jcode-app-core/src/server/debug_server_state/memory.rs
// ├── crates/jcode-base/src/compaction/strategy.rs
// ├── crates/jcode-base/src/embedding_backend.rs
// ├── crates/jcode-base/src/lib.rs
// └── crates/jcode-base/src/memory/similarity.rs
//! Stub embedding module when the `embeddings` feature is disabled.
//!
//! Provides the same public API as the real embedding module but all
//! operations return errors or no-ops.

use crate::logging;
use anyhow::Result;
use std::time::Duration;

pub type EmbeddingVec = Vec<f32>;

pub use crate::runtime_memory_log::EmbedderStats;

pub struct Embedder;

impl Embedder {
    pub fn load() -> Result<Self> {
        logging::warn("embedding load requested but embeddings feature is disabled");
        anyhow::bail!("Embeddings feature not compiled in this build")
    }
}

pub fn get_embedder() -> Result<std::sync::Arc<Embedder>> {
    logging::warn("embedding handle requested but embeddings feature is disabled");
    anyhow::bail!("Embeddings feature not compiled in this build")
}

pub fn embed(text: &str) -> Result<EmbeddingVec> {
    logging::warn(&format!(
        "embedding request rejected because embeddings feature is disabled bytes={}",
        text.len()
    ));
    anyhow::bail!("Embeddings feature not compiled in this build")
}

pub fn maybe_unload_if_idle(idle_for: Duration) -> bool {
    logging::debug(&format!(
        "embedding idle unload skipped in stub idle_secs={}",
        idle_for.as_secs()
    ));
    false
}

pub fn unload_now() -> bool {
    logging::debug("embedding unload skipped in stub");
    false
}

pub fn stats() -> EmbedderStats {
    logging::debug("returning embedding stub stats");
    EmbedderStats {
        loaded: false,
        model_artifact_bytes: 0,
        tokenizer_artifact_bytes: 0,
        total_artifact_bytes: 0,
        load_count: 0,
        unload_count: 0,
        embed_calls: 0,
        embed_failures: 0,
        total_embed_ms: 0,
        avg_embed_ms: None,
        idle_secs: None,
        loaded_secs: None,
        cache_hits: 0,
        cache_size: 0,
        cache_bytes_estimate: 0,
        embedding_dim: embedding_dim(),
    }
}

pub fn cosine_similarity(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        logging::debug(&format!(
            "embedding cosine similarity returning zero len_a={} len_b={}",
            a.len(),
            b.len()
        ));
        return 0.0;
    }
    let dot: f32 = a.iter().zip(b.iter()).map(|(x, y)| x * y).sum();
    let norm_a: f32 = a.iter().map(|x| x * x).sum::<f32>().sqrt();
    let norm_b: f32 = b.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm_a == 0.0 || norm_b == 0.0 {
        logging::debug("embedding cosine similarity returning zero for zero norm vector");
        return 0.0;
    }
    dot / (norm_a * norm_b)
}

pub fn batch_cosine_similarity(query: &[f32], candidates: &[&[f32]]) -> Vec<f32> {
    let dim = query.len();
    if dim == 0 || candidates.is_empty() {
        logging::debug(&format!(
            "embedding batch similarity short-circuited query_dim={} candidates={}",
            dim,
            candidates.len()
        ));
        return vec![0.0; candidates.len()];
    }
    candidates
        .iter()
        .map(|c| {
            if c.len() != dim {
                0.0
            } else {
                c.iter().zip(query.iter()).map(|(a, b)| a * b).sum()
            }
        })
        .collect()
}

pub fn find_similar(
    query: &[f32],
    candidates: &[EmbeddingVec],
    threshold: f32,
    top_k: usize,
) -> Vec<(usize, f32)> {
    logging::debug(&format!(
        "embedding stub find_similar candidates={} threshold={threshold} top_k={top_k}",
        candidates.len()
    ));
    let refs: Vec<&[f32]> = candidates.iter().map(|v| v.as_slice()).collect();
    let scores = batch_cosine_similarity(query, &refs);
    jcode_memory_types::ranking::top_k_by_score(
        scores
            .into_iter()
            .enumerate()
            .filter(|(_, score)| *score >= threshold),
        top_k,
    )
}

pub fn is_model_available() -> bool {
    logging::debug("embedding model availability checked in stub: false");
    false
}

pub const fn embedding_dim() -> usize {
    384
}

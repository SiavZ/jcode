// Purpose: Load a memory graph file as the benchmark corpus.
// Invariants: Retrieval sees active memories only.
// Outbound module/file tree:
// src/bin/memory_recall_bench/corpus.rs
// ├── crates/jcode-base/src/memory_graph.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
use anyhow::{Context, Result};
use jcode::memory_graph::MemoryGraph;
use std::collections::{HashMap, HashSet};
use std::path::Path;

// ---------------- Corpus ----------------

#[derive(Clone)]
pub(super) struct CorpusMemory {
    pub(super) id: String,
    pub(super) content: String,
    // Parsed from the corpus fixture for completeness; not used by the current
    // recall scoring path.
    #[allow(dead_code)]
    pub(super) category: String,
    pub(super) embedding: Option<Vec<f32>>,
    #[allow(dead_code)]
    pub(super) graph: String,
    pub(super) source: Option<String>,
    pub(super) active: bool,
    pub(super) confidence: f32,
    pub(super) strength: u32,
    pub(super) age_days: f32,
}

pub(super) struct Corpus {
    pub(super) memories: Vec<CorpusMemory>,
    /// 1-hop expansion adjacency: memory id -> related memory ids reachable via
    /// recall-useful edges (relates_to / derived_from / supersedes).
    pub(super) expand_edges: HashMap<String, Vec<String>>,
}

impl Corpus {
    /// Load a single graph file as the search corpus.
    pub(super) fn load_graph_file(path: &Path) -> Result<Corpus> {
        let graph = load_graph(path)?;
        let graph_name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("unknown")
            .to_string();
        let now = chrono::Utc::now();
        let memories = graph
            .memories
            .values()
            .map(|m| CorpusMemory {
                id: m.id.clone(),
                content: m.content.clone(),
                category: m.category.to_string(),
                embedding: m.embedding.clone(),
                graph: graph_name.clone(),
                source: m.source.clone(),
                active: m.active,
                confidence: m.confidence,
                strength: m.strength,
                age_days: (now - m.updated_at).num_seconds().max(0) as f32 / 86_400.0,
            })
            .collect();

        // Build 1-hop expansion adjacency from recall-useful edge kinds only
        // (skip has_tag / in_cluster which fan out to huge sets).
        let active_ids: HashSet<String> = graph
            .memories
            .values()
            .filter(|m| m.active)
            .map(|m| m.id.clone())
            .collect();
        let mut expand_edges: HashMap<String, Vec<String>> = HashMap::new();
        for (src, edges) in &graph.edges {
            if !active_ids.contains(src) {
                continue;
            }
            for e in edges {
                let kind = format!("{:?}", e.kind).to_lowercase();
                let useful = kind.contains("relatesto")
                    || kind.contains("derivedfrom")
                    || kind.contains("supersedes");
                if useful && active_ids.contains(&e.target) {
                    expand_edges
                        .entry(src.clone())
                        .or_default()
                        .push(e.target.clone());
                }
            }
        }

        Ok(Corpus {
            memories,
            expand_edges,
        })
    }

    pub(super) fn active(&self) -> impl Iterator<Item = &CorpusMemory> {
        self.memories.iter().filter(|m| m.active)
    }
}

pub(super) fn load_graph(path: &Path) -> Result<MemoryGraph> {
    let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    let graph: MemoryGraph =
        serde_json::from_slice(&bytes).with_context(|| format!("parsing {}", path.display()))?;
    Ok(graph)
}

// Purpose: Keep graph types and their version accessible through the original memory_graph module.
// Invariants: Re-export the shared graph definitions without duplicating their schema or state.
// Outbound module/file tree:
// crates/jcode-base/src/memory_graph.rs
// └── crates/jcode-base/src/memory_types.rs
// Inbound consuming file tree:
// crates/jcode-base/src/memory_graph.rs
// ├── crates/jcode-app-core/src/ambient/prompt/observations.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-base/src/memory.rs
// ├── crates/jcode-base/src/memory/cache.rs
// ├── crates/jcode-base/src/memory/graph_store.rs
// ├── crates/jcode-base/src/memory/pending.rs
// ├── crates/jcode-base/src/memory/pending/scoped_tests.rs
// ├── crates/jcode-base/src/memory_jev/selection_tests.rs
// └── src/bin/memory_recall_bench/corpus.rs
//! Compatibility re-export for graph-based memory storage.

pub use crate::memory_types::{
    ClusterEntry, Edge, EdgeKind, GRAPH_VERSION, GraphMetadata, MemoryGraph, TagEntry,
};

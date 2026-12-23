// Purpose: Expose the shared memory package under the base crate memory_types path.
// Invariants: Consumers share the same entry, store, ranking and graph types across crate boundaries.
// Outbound module/file tree:
// crates/jcode-base/src/memory_types.rs
// └── crates/jcode-memory-types/src/lib.rs
// Inbound consuming file tree:
// crates/jcode-base/src/memory_types.rs
// ├── crates/jcode-app-core/src/tool/memory.rs
// ├── crates/jcode-base/src/embedding_backend.rs
// ├── crates/jcode-base/src/embedding_backend/tests.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-base/src/memory.rs
// ├── crates/jcode-base/src/memory/activity.rs
// ├── crates/jcode-base/src/memory/extraction.rs
// ├── crates/jcode-base/src/memory/graph_store.rs
// ├── crates/jcode-base/src/memory/graph_tests.rs
// ├── crates/jcode-base/src/memory/pending.rs
// ├── crates/jcode-base/src/memory/pending/delivery.rs
// ├── crates/jcode-base/src/memory/pending/scoped_tests.rs
// ├── crates/jcode-base/src/memory/ranking.rs
// ├── crates/jcode-base/src/memory/ranking_tests.rs
// ├── crates/jcode-base/src/memory/retrieval.rs
// ├── crates/jcode-base/src/memory/similarity.rs
// ├── crates/jcode-base/src/memory_agent.rs
// ├── crates/jcode-base/src/memory_graph.rs
// ├── crates/jcode-base/src/memory_jev.rs
// ├── crates/jcode-base/src/memory_jev/selection_tests.rs
// ├── crates/jcode-base/src/memory_jev_tests.rs
// ├── crates/jcode-base/src/memory_log.rs
// ├── crates/jcode-base/src/memory_rerank.rs
// ├── crates/jcode-base/src/memory_rerank/tests.rs
// └── crates/jcode-base/src/memory_tests.rs
pub use jcode_memory_types::*;

// Purpose: Expose the shared topology builder, node scoring and graph types under the widget API.
// Invariants: Keep topology construction in the shared TUI core so the graph representation stays identical.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/info_widget_graph.rs
// └── crates/jcode-tui-core/src/graph_topology.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/info_widget_graph.rs
// └── crates/jcode-tui/src/tui/info_widget.rs
//! Compatibility re-export for memory graph topology helpers.

pub use jcode_tui_core::{GraphEdge, GraphNode, build_graph_topology, graph_node_score};

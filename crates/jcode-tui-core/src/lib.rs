// Purpose: Expose terminal selection, memory graph, input, frame stability and stream pacing primitives.
// Invariants: Keep the key binding and Korean input namespaces public and re-export the recorder and buffer types.
// Outbound module/file tree:
// crates/jcode-tui-core/src/lib.rs
// ├── crates/jcode-tui-core/src/anchor_stability.rs
// ├── crates/jcode-tui-core/src/copy_selection.rs
// ├── crates/jcode-tui-core/src/graph_topology.rs
// ├── crates/jcode-tui-core/src/keybind.rs
// ├── crates/jcode-tui-core/src/korean_input.rs
// └── crates/jcode-tui-core/src/stream_buffer.rs
// Inbound consuming file tree:
// crates/jcode-tui-core/src/lib.rs
// ├── crates/jcode-tui/src/tui/app/local.rs
// ├── crates/jcode-tui/src/tui/app/remote/disconnected.rs
// ├── crates/jcode-tui/src/tui/app/remote/terminal.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests/korean_input.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_01/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/hotkey_feedback_e2e.rs
// ├── crates/jcode-tui/src/tui/app/tests/jump_to_bottom.rs
// ├── crates/jcode-tui/src/tui/app/tests/smoothness_benchmark.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/tui/panel_state.rs
// └── crates/jcode-tui/src/tui/ui_diagram_pane.rs
#![deny(unsafe_code)]
pub mod copy_selection;
pub mod graph_topology;
pub use copy_selection::{
    CopySelectionPane, CopySelectionPoint, CopySelectionRange, CopySelectionStatus,
};
pub use graph_topology::{GraphEdge, GraphNode, build_graph_topology, graph_node_score};

pub mod anchor_stability;
pub mod keybind;
pub mod korean_input;
pub mod stream_buffer;

pub use anchor_stability::{
    AnchorDiff, AnchorFrame, AnchorStabilityRecorder, AnchorStabilityReport, BLANK_ROW_HASH,
    JarringEvent, JarringKind,
};
pub use stream_buffer::{
    SeriesStats, StreamBuffer, StreamBufferMemoryProfile, StreamJitterProfile, StreamKind, StreamOp,
};

// Purpose: Record which raw line and column span supplied a wrapped transcript row.
// Invariants: Store the source line and both column offsets together so reflow can resolve content positions.
// Outbound module/file tree:
// crates/jcode-tui-messages/src/wrapped_line_map.rs
// └── none
// Inbound consuming file tree:
// crates/jcode-tui-messages/src/wrapped_line_map.rs
// ├── crates/jcode-tui-messages/src/anchor.rs
// ├── crates/jcode-tui-messages/src/lib.rs
// ├── crates/jcode-tui-messages/src/prepared.rs
// ├── crates/jcode-tui/src/tui/ui/copy_selection/tests.rs
// ├── crates/jcode-tui/src/tui/ui/copy_snapshots.rs
// ├── crates/jcode-tui/src/tui/ui/copy_viewport.rs
// ├── crates/jcode-tui/src/tui/ui_input/input_wrapping.rs
// ├── crates/jcode-tui/src/tui/ui_memory_estimates.rs
// ├── crates/jcode-tui/src/tui/ui_memory_estimates/diagnostic_tests.rs
// ├── crates/jcode-tui/src/tui/ui_memory_estimates/payload_sizes.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/body_builder.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/body_incremental.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/prompt_lines.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/streaming.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/wrapping.rs
// ├── crates/jcode-tui/src/tui/ui_tests/basic/body_cache/incremental_prepare.rs
// └── crates/jcode-tui/src/tui/ui_tests/basic/frame_flicker.rs
#[derive(Clone, Copy, Debug)]
pub struct WrappedLineMap {
    pub raw_line: usize,
    pub start_col: usize,
    pub end_col: usize,
}

// Purpose: Record which raw line and column span supplied a wrapped transcript row.
// Invariants: Store the source line and both column offsets together so reflow can resolve content positions.
// Outbound module/file tree:
// crates/jcode-tui-messages/src/wrapped_line_map.rs
// └── none
// Inbound consuming file tree:
// crates/jcode-tui-messages/src/wrapped_line_map.rs
// ├── crates/jcode-tui-messages/src/anchor.rs
// ├── crates/jcode-tui-messages/src/lib.rs
// └── crates/jcode-tui-messages/src/prepared.rs
#[derive(Clone, Copy, Debug)]
pub struct WrappedLineMap {
    pub raw_line: usize,
    pub start_col: usize,
    pub end_col: usize,
}

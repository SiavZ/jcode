// Purpose: Apply Markdown continuation gutters when wrapping lines and expose progress rows.
// Invariants: Pass the same prefix policy to single and multi-line wrapping.
// Outbound module/file tree:
// crates/jcode-tui-markdown/src/display_helpers.rs
// ├── crates/jcode-tui-markdown/src/markdown_wrap.rs
// ├── crates/jcode-tui-markdown/src/spacing.rs
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-markdown/src/display_helpers.rs
// ├── crates/jcode-tui-markdown/src/adapter_parity_tests.rs
// ├── crates/jcode-tui-markdown/src/lib.rs
// ├── crates/jcode-tui-markdown/src/markdown_links.rs
// ├── crates/jcode-tui-markdown/src/markdown_tests/cases/list_spacing.rs
// ├── crates/jcode-tui-markdown/src/markdown_tests/cases/rendering.rs
// ├── crates/jcode-tui-markdown/src/markdown_tests/cases/structured_alignment.rs
// ├── crates/jcode-tui-markdown/src/markdown_tests/cases/wrapping_currency.rs
// └── crates/jcode-tui-markdown/src/render_core_adapter.rs
use super::*;

/// Render markdown with optional width constraint for tables
pub fn wrap_line(line: Line<'static>, width: usize) -> Vec<Line<'static>> {
    wrap::wrap_line(line, width, repeated_gutter_prefix)
}

pub fn wrap_lines(lines: Vec<Line<'static>>, width: usize) -> Vec<Line<'static>> {
    wrap::wrap_lines(lines, width, repeated_gutter_prefix)
}

pub fn progress_bar(progress: f32, width: usize) -> String {
    wrap::progress_bar(progress, width)
}

pub fn progress_line(label: &str, progress: f32, width: usize) -> Line<'static> {
    wrap::progress_line(label, progress, width)
}

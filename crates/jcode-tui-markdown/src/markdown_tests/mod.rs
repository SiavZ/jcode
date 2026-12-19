// Purpose: Provide text extraction and scoped spacing helpers for Markdown cases.
// Invariants: Restore spacing overrides after each render and join logical lines consistently.
// Outbound module/file tree:
// crates/jcode-tui-markdown/src/markdown_tests/mod.rs
// ├── crates/jcode-tui-markdown/src/markdown_context.rs
// ├── crates/jcode-tui-markdown/src/markdown_render_full.rs
// ├── crates/jcode-tui-markdown/src/markdown_tests/cases.rs
// ├── crates/jcode-tui-markdown/src/markdown_types.rs
// └── external: ratatui [test]
use super::*;

fn line_to_string(line: &Line<'_>) -> String {
    line.spans.iter().map(|s| s.content.as_ref()).collect()
}

fn leading_spaces(text: &str) -> usize {
    text.chars().take_while(|c| *c == ' ').count()
}

fn render_markdown_with_mode(text: &str, mode: MarkdownSpacingMode) -> Vec<Line<'static>> {
    with_markdown_spacing_mode_override(Some(mode), || render_markdown(text))
}

fn render_markdown_with_width_and_mode(
    text: &str,
    width: usize,
    mode: MarkdownSpacingMode,
) -> Vec<Line<'static>> {
    with_markdown_spacing_mode_override(Some(mode), || {
        render_markdown_with_width(text, Some(width))
    })
}

fn lines_to_string(lines: &[Line<'_>]) -> String {
    lines
        .iter()
        .map(line_to_string)
        .collect::<Vec<_>>()
        .join("\n")
}

mod cases;

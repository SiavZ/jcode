// Purpose: Identify rendered Markdown table rows that must bypass prose wrapping.
// Invariants: Recognition spans styled segments and accepts both cell separators and header rules.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_pinned_table.rs
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/ui_pinned_table.rs
// ├── crates/jcode-tui/src/tui/ui_pinned.rs
// └── crates/jcode-tui/src/tui/ui_pinned/image_paths.rs
use ratatui::text::Line;

pub(crate) fn is_rendered_table_line(line: &Line<'_>) -> bool {
    let text: String = line
        .spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect();
    text.contains(" │ ") || text.contains("─┼─")
}

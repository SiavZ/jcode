// Purpose: Clip widget text to a terminal cell budget and flatten line breaks in task labels.
// Invariants: Slice only on character boundaries and reserve no cells for an ellipsis.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/info_widget_text.rs
// └── external: unicode-width [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/info_widget_text.rs
// ├── crates/jcode-tui/src/tui/info_widget.rs
// ├── crates/jcode-tui/src/tui/info_widget_cache.rs
// ├── crates/jcode-tui/src/tui/info_widget_commits.rs
// ├── crates/jcode-tui/src/tui/info_widget_content.rs
// ├── crates/jcode-tui/src/tui/info_widget_git.rs
// ├── crates/jcode-tui/src/tui/info_widget_identity.rs
// ├── crates/jcode-tui/src/tui/info_widget_memory_pipeline.rs
// ├── crates/jcode-tui/src/tui/info_widget_memory_render.rs
// ├── crates/jcode-tui/src/tui/info_widget_memory_utils.rs
// ├── crates/jcode-tui/src/tui/info_widget_swarm.rs
// ├── crates/jcode-tui/src/tui/info_widget_swarm_background.rs
// ├── crates/jcode-tui/src/tui/info_widget_timeline.rs
// ├── crates/jcode-tui/src/tui/info_widget_tips.rs
// └── crates/jcode-tui/src/tui/info_widget_usage.rs
use unicode_width::UnicodeWidthChar;

/// Longest prefix of `s` that fits `max_cells` display cells.
///
/// Info widgets live in a narrow margin, so a cut row ends at the widget edge
/// with no ellipsis: every cell carries content instead of `...`.
pub(super) fn clip(s: &str, max_cells: usize) -> String {
    let mut used = 0;
    for (idx, ch) in s.char_indices() {
        used += ch.width().unwrap_or(0);
        if used > max_cells {
            return s[..idx].trim_end().to_string();
        }
    }
    s.to_string()
}

pub(super) fn truncate_task_label(label: &str, max_width: usize) -> String {
    let label = label.replace(['\r', '\n'], " ");
    clip(&label, max_width)
}

#[cfg(test)]
mod tests {
    use super::clip;

    #[test]
    fn clip_fills_the_width_without_an_ellipsis() {
        assert_eq!(clip("eagle running - keep going", 15), "eagle running -");
        assert_eq!(clip("short", 15), "short");
        assert_eq!(clip("abc", 0), "");
        // Trailing space at the cut is dropped, not rendered.
        assert_eq!(clip("ab cd", 3), "ab");
    }

    #[test]
    fn clip_counts_display_cells_not_chars() {
        // Each CJK glyph is two cells: only two fit in five.
        assert_eq!(clip("日本語テキスト", 5), "日本");
    }
}

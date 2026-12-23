// Purpose: Check that selections over formulas copy the LaTeX source and keep the lines around it.
// Invariants: Cover image, Unicode and partially selected formulas.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui/copy_selection/tests.rs
// ├── crates/jcode-tui-core/src/copy_selection.rs
// ├── crates/jcode-tui-markdown/src/markdown_render_full.rs
// ├── crates/jcode-tui-markdown/src/markdown_types.rs
// ├── crates/jcode-tui-messages/src/prepared.rs
// ├── crates/jcode-tui-messages/src/wrapped_line_map.rs
// ├── crates/jcode-tui/src/tui/ui/copy_selection.rs
// ├── crates/jcode-tui/src/tui/ui/copy_viewport.rs
// ├── crates/jcode-tui/src/tui/ui/display_width.rs
// ├── external: ratatui [test]
// └── external: std [test]
use super::*;
use jcode_tui_markdown::CopyTargetKind;
use jcode_tui_messages::{CopyTarget, PreparedChatFrame, PreparedMessages, WrappedLineMap};
use ratatui::layout::Rect;
use ratatui::text::Line;
use std::sync::Arc;

fn math_snapshot() -> CopyViewportSnapshot {
    math_snapshot_with(&[
        "before",
        "  math",
        "\0IIMG:000000001a7ec0de:0002:0014\0",
        "",
        "after",
    ])
}

/// A Unicode (text) display-math frame, as drawn without a TeX toolchain.
fn unicode_math_snapshot() -> CopyViewportSnapshot {
    math_snapshot_with(&["before", "┌─ math", "│ x² + α", "└─", "after"])
}

fn math_snapshot_with(lines: &[&str]) -> CopyViewportSnapshot {
    let plain: Vec<String> = lines.iter().map(|line| line.to_string()).collect();
    let wrapped_lines = plain.iter().cloned().map(Line::from).collect();
    let maps = plain
        .iter()
        .enumerate()
        .map(|(raw_line, text)| WrappedLineMap {
            raw_line,
            start_col: 0,
            end_col: line_display_width(text),
        })
        .collect();
    let prepared = PreparedMessages {
        wrapped_lines,
        wrapped_plain_lines: Arc::new(plain.clone()),
        wrapped_copy_offsets: Arc::new(vec![0; plain.len()]),
        raw_plain_lines: Arc::new(plain.clone()),
        wrapped_line_map: Arc::new(maps),
        wrapped_user_indices: Vec::new(),
        wrapped_user_prompt_starts: Vec::new(),
        wrapped_user_prompt_ends: Vec::new(),
        user_prompt_texts: Vec::new(),
        image_regions: Vec::new(),
        edit_tool_ranges: Vec::new(),
        copy_targets: vec![CopyTarget {
            kind: CopyTargetKind::Math { display: true },
            content: "$$\nx^2 + \\alpha\n$$".to_string(),
            start_line: 1,
            end_line: 4,
            badge_line: 1,
        }],
        message_boundaries: Vec::new(),
        mermaid_pending_epoch: None,
    };
    CopyViewportSnapshot {
        pane: crate::tui::CopySelectionPane::Chat,
        data: CopyViewportData::ChatFrame {
            prepared: Arc::new(PreparedChatFrame::from_single(Arc::new(prepared))),
        },
        scroll: 0,
        visible_end: plain.len(),
        content_area: Rect::new(0, 0, 80, plain.len() as u16),
        left_margins: vec![0; plain.len()],
    }
}

fn point(line: usize, column: usize) -> crate::tui::CopySelectionPoint {
    crate::tui::CopySelectionPoint {
        pane: crate::tui::CopySelectionPane::Chat,
        abs_line: line,
        column,
    }
}

#[test]
fn selection_replaces_latex_image_rows_with_source_and_preserves_neighbors() {
    let snapshot = math_snapshot();
    let copied = copy_selection_text_from_raw_lines(&snapshot, point(0, 0), point(4, 5))
        .expect("selection should resolve");
    assert_eq!(copied, "before\n$$\nx^2 + \\alpha\n$$\nafter");
    assert!(!copied.contains("IIMG"));
    assert_eq!(
        copy_selection_metrics_from_raw_lines(&snapshot, point(0, 0), point(4, 5)),
        Some((copied.chars().count(), copied.split('\n').count()))
    );
}

#[test]
fn selection_over_unicode_inline_math_copies_latex_source() {
    let rendered = jcode_tui_markdown::render_markdown(r"Identity $e^{i\pi_{7}} + 1 = 0$ holds");
    let line = rendered
        .iter()
        .map(|line| {
            line.spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect::<String>()
        })
        .find(|text| text.starts_with("Identity"))
        .expect("prose line");
    let width = line_display_width(&line);
    assert_eq!(
        semantic_slice(&line, 0, width),
        r"Identity $e^{i\pi_{7}} + 1 = 0$ holds"
    );
    // A partial drag inside the formula copies only the highlighted glyphs.
    assert_eq!(
        semantic_slice(&line, 10, 12),
        display_col_slice_copy(&line, 10, 12)
    );
    assert!(!semantic_slice(&line, 10, 12).contains('$'));
    assert_eq!(semantic_slice(&line, 0, 8), "Identity");
}

#[test]
fn selection_inside_latex_image_copies_complete_source() {
    let snapshot = math_snapshot();
    assert_eq!(
        copy_selection_text_from_raw_lines(&snapshot, point(1, 0), point(3, 0)),
        Some("$$\nx^2 + \\alpha\n$$".to_string())
    );
}

#[test]
fn partial_selection_inside_unicode_math_frame_copies_highlighted_glyphs() {
    let snapshot = unicode_math_snapshot();
    assert_eq!(
        copy_selection_text_from_raw_lines(&snapshot, point(2, 2), point(2, 4)),
        Some("x²".to_string())
    );
    assert_eq!(
        copy_selection_metrics_from_raw_lines(&snapshot, point(2, 2), point(2, 4)),
        Some((2, 1))
    );
}

#[test]
fn full_selection_of_unicode_math_frame_copies_latex_source() {
    let snapshot = unicode_math_snapshot();
    let source = "$$\nx^2 + \\alpha\n$$".to_string();
    // From the first glyph, from the gutter, and from the frame label.
    for start in [point(2, 2), point(2, 0), point(1, 0)] {
        assert_eq!(
            copy_selection_text_from_raw_lines(&snapshot, start, point(2, 8)),
            Some(source.clone()),
            "{start:?}"
        );
    }
    assert_eq!(
        copy_selection_text_from_raw_lines(&snapshot, point(0, 0), point(4, 5)),
        Some(format!("before\n{source}\nafter"))
    );
}

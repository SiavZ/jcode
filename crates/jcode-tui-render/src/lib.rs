// Purpose: Draw rounded boxes and clip styled lines with optional ellipses and suffix preservation.
// Invariants: Measure graphemes in terminal cells and reserve suffix space before truncating a prefix.
// Outbound module/file tree:
// crates/jcode-tui-render/src/lib.rs
// ├── crates/jcode-tui-render/src/chrome.rs
// ├── crates/jcode-tui-render/src/layout.rs
// ├── crates/jcode-tui-render/src/memory_tiles.rs
// ├── crates/jcode-tui-render/src/swarm_gallery.rs
// ├── crates/jcode-tui-render/src/swarm_tiles.rs
// ├── external: ratatui [runtime]
// └── external: unicode-width [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-render/src/lib.rs
// ├── crates/jcode-tui/src/tui/dialog/body.rs
// ├── crates/jcode-tui/src/tui/dialog_rendering.rs
// ├── crates/jcode-tui/src/tui/info_widget_identity.rs
// ├── crates/jcode-tui/src/tui/info_widget_model.rs
// ├── crates/jcode-tui/src/tui/info_widget_usage.rs
// ├── crates/jcode-tui/src/tui/session_picker/canvas.rs
// ├── crates/jcode-tui/src/tui/session_picker/list.rs
// ├── crates/jcode-tui/src/tui/session_picker/rows.rs
// ├── crates/jcode-tui/src/tui/session_picker/search_input.rs
// ├── crates/jcode-tui/src/tui/ui_header.rs
// ├── crates/jcode-tui/src/tui/ui_header/account_router_inventory/quota.rs
// ├── crates/jcode-tui/src/tui/ui_inline_image/sections.rs
// ├── crates/jcode-tui/src/tui/ui_inline_image_tests.rs
// ├── crates/jcode-tui/src/tui/ui_inline_image_tests/anchors.rs
// ├── crates/jcode-tui/src/tui/ui_input/live_status.rs
// ├── crates/jcode-tui/src/tui/ui_input/overscroll_layout.rs
// ├── crates/jcode-tui/src/tui/ui_input/queued_messages.rs
// ├── crates/jcode-tui/src/tui/ui_input/status_tests.rs
// ├── crates/jcode-tui/src/tui/ui_messages/background_progress.rs
// ├── crates/jcode-tui/src/tui/ui_messages/background_task.rs
// ├── crates/jcode-tui/src/tui/ui_messages/inline_diff.rs
// ├── crates/jcode-tui/src/tui/ui_messages/overnight.rs
// ├── crates/jcode-tui/src/tui/ui_messages/scheduled.rs
// ├── crates/jcode-tui/src/tui/ui_messages/swarm_await.rs
// ├── crates/jcode-tui/src/tui/ui_messages/swarm_completion_lanes.rs
// ├── crates/jcode-tui/src/tui/ui_messages/swarm_message.rs
// ├── crates/jcode-tui/src/tui/ui_messages/swarm_notification.rs
// ├── crates/jcode-tui/src/tui/ui_messages/system_notice.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_card.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_completion.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_items.rs
// ├── crates/jcode-tui/src/tui/ui_messages/tool_inline_diff.rs
// ├── crates/jcode-tui/src/tui/ui_messages/tool_memory_cards.rs
// ├── crates/jcode-tui/src/tui/ui_messages/usage.rs
// ├── crates/jcode-tui/src/tui/ui_messages/usage_provider_card.rs
// ├── crates/jcode-tui/src/tui/ui_messages/usage_report.rs
// ├── crates/jcode-tui/src/tui/ui_messages_tool_rendering.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/body_builder.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/frame_compose.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/wrapping.rs
// ├── crates/jcode-tui/src/tui/ui_tests/basic/cache_equivalence_tests.rs
// ├── crates/jcode-tui/src/tui/ui_tests/diagrams/fitted_image.rs
// ├── crates/jcode-tui/src/tui/ui_tests/rendering.rs
// ├── crates/jcode-tui/src/tui/ui_tests/tools.rs
// ├── crates/jcode-tui/src/tui/ui_todo_changes.rs
// ├── crates/jcode-tui/src/tui/ui_todo_stages/agents.rs
// ├── crates/jcode-tui/src/tui/ui_todo_stages/lane_heading.rs
// ├── crates/jcode-tui/src/tui/ui_todo_stages/lane_row.rs
// ├── crates/jcode-tui/src/tui/ui_tools/usage_header.rs
// └── crates/jcode-tui/src/tui/ui_viewport/pinned_todo_areas.rs
#![deny(unsafe_code)]
pub mod chrome;
pub mod layout;
pub mod memory_tiles;
pub mod swarm_gallery;
pub mod swarm_tiles;

use ratatui::prelude::{Line, Span, Style};
use unicode_width::UnicodeWidthStr;

pub fn render_rounded_box(
    title: &str,
    content: Vec<Line<'static>>,
    max_width: usize,
    border_style: Style,
) -> Vec<Line<'static>> {
    if content.is_empty() || max_width < 6 {
        return Vec::new();
    }

    let max_content_width = content
        .iter()
        .map(|line| line.width())
        .max()
        .unwrap_or(0)
        .min(max_width.saturating_sub(4));

    let truncated_title = truncate_line_with_ellipsis_to_width(
        &Line::from(Span::raw(format!(" {} ", title))),
        max_width.saturating_sub(2).max(1),
    );
    let title_text = line_plain_text(&truncated_title);
    let title_len = truncated_title.width();
    let box_content_width = max_content_width.max(title_len.saturating_sub(2));

    if box_content_width < 6 {
        return Vec::new();
    }

    let box_width = box_content_width + 4;
    let border_chars = box_width.saturating_sub(title_len + 2);
    let left_border = "─".repeat(border_chars / 2);
    let right_border = "─".repeat(border_chars - border_chars / 2);

    let mut lines: Vec<Line<'static>> = Vec::new();
    lines.push(Line::from(Span::styled(
        format!("╭{}{}{}╮", left_border, title_text, right_border),
        border_style,
    )));

    for line in content {
        let truncated = truncate_line_to_width(&line, box_content_width);
        let padding = box_content_width.saturating_sub(truncated.width());
        let mut spans: Vec<Span<'static>> = Vec::new();
        spans.push(Span::styled("│ ", border_style));
        spans.extend(truncated.spans);
        if padding > 0 {
            spans.push(Span::raw(" ".repeat(padding)));
        }
        spans.push(Span::styled(" │", border_style));
        lines.push(Line::from(spans));
    }

    let bottom_border = "─".repeat(box_width.saturating_sub(2));
    lines.push(Line::from(Span::styled(
        format!("╰{}╯", bottom_border),
        border_style,
    )));

    lines
}

pub fn truncate_line_to_width(line: &Line<'static>, width: usize) -> Line<'static> {
    let mut spans: Vec<Span<'static>> = Vec::new();
    let mut remaining = width;
    for span in &line.spans {
        if remaining == 0 {
            break;
        }
        let span_width = span.width();
        if span_width <= remaining {
            spans.push(span.clone());
            remaining -= span_width;
        } else {
            let mut clipped = String::new();
            for grapheme in span.styled_graphemes(Style::default()) {
                let cells = grapheme.symbol.width();
                if cells > remaining {
                    break;
                }
                clipped.push_str(grapheme.symbol);
                remaining -= cells;
            }
            if !clipped.is_empty() {
                spans.push(Span::styled(clipped, span.style));
            }
            break;
        }
    }

    let mut truncated = Line::from(spans).style(line.style);
    truncated.alignment = line.alignment;
    truncated
}

pub fn truncate_line_with_ellipsis_to_width(line: &Line<'static>, width: usize) -> Line<'static> {
    if width == 0 {
        return Line::from("");
    }
    if line.width() <= width {
        return line.clone();
    }

    let mut truncated = truncate_line_to_width(line, width - 1);
    let style = truncated.spans.last().map_or(line.style, |span| span.style);
    truncated.spans.push(Span::styled("…", style));
    truncated
}

pub fn truncate_line_preserving_suffix_to_width(
    prefix: &Line<'static>,
    suffix: &Line<'static>,
    width: usize,
) -> Line<'static> {
    if width == 0 {
        return Line::from("");
    }

    if suffix.width() == 0 {
        return truncate_line_with_ellipsis_to_width(prefix, width);
    }

    let mut combined_spans = prefix.spans.clone();
    combined_spans.extend(suffix.spans.clone());
    let mut combined = Line::from(combined_spans);
    combined.alignment = prefix.alignment;
    if combined.width() <= width {
        return combined;
    }

    let suffix_width = suffix.width();
    if suffix_width >= width {
        let mut truncated = truncate_line_with_ellipsis_to_width(suffix, width);
        truncated.alignment = prefix.alignment;
        return truncated;
    }

    let prefix_budget = width.saturating_sub(suffix_width);
    let mut prefix_part = truncate_line_with_ellipsis_to_width(prefix, prefix_budget);
    prefix_part.spans.extend(suffix.spans.clone());
    prefix_part.alignment = prefix.alignment;
    prefix_part
}

pub fn line_plain_text(line: &Line<'_>) -> String {
    line.spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect::<String>()
}

#[test]
fn compact_rows_clip_whole_graphemes_at_every_width() {
    let styled = Line::from("東京").style(Style::new().fg(ratatui::style::Color::Red));
    let clipped = truncate_line_with_ellipsis_to_width(&styled, 1);
    assert_eq!(clipped.spans[0].style, styled.style);
    for cluster in ["❤️", "👨‍👩‍👧‍👦", "東", "é"] {
        let line = Line::from(format!("{cluster}abc"));
        for width in 0..=line.width() {
            for ellipsis in [false, true] {
                let clipped = if ellipsis {
                    truncate_line_with_ellipsis_to_width(&line, width)
                } else {
                    truncate_line_to_width(&line, width)
                };
                let suffix = if ellipsis && width > 0 && width < line.width() {
                    "…"
                } else {
                    ""
                };
                let budget = width - suffix.width();
                let expected = if budget >= cluster.width() {
                    format!("{cluster}{}{suffix}", &"abc"[..budget - cluster.width()])
                } else {
                    suffix.to_string()
                };
                assert_eq!(line_plain_text(&clipped), expected, "{cluster} at {width}");
                assert!(clipped.width() <= width);
            }
        }
    }
}

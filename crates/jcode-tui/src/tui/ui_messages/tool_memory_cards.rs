// Purpose: Render the cards of saved and recalled memories.
// Invariants: Return nothing if a recall lists no memories, so the plain tool row is shown.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_messages/tool_memory_cards.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-tui-messages/src/cache.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui-render/src/lib.rs
// ├── crates/jcode-tui-render/src/memory_tiles.rs
// ├── crates/jcode-tui-render/src/memory_tiles/grid.rs
// ├── crates/jcode-tui-style/src/color.rs
// └── crates/jcode-tui-style/src/theme.rs
use super::*;

pub(super) fn render_memory_store_card(
    tc: &ToolCall,
    width: u16,
    centered: bool,
    usage_label: impl Fn() -> String,
) -> Vec<Line<'static>> {
    let mut lines: Vec<Line<'static>> = Vec::new();
    let content = tc
        .input
        .get("content")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let category = tc
        .input
        .get("category")
        .and_then(|v| v.as_str())
        .or_else(|| tc.input.get("tag").and_then(|v| v.as_str()))
        .unwrap_or("fact");
    let title = format!("🧠 saved ({}) · {}", category, usage_label());
    let border_style = Style::default().fg(rgb(255, 200, 100));
    let text_style = Style::default().fg(dim_color());
    let max_box = (width.saturating_sub(4) as usize).min(72);
    let inner_width = max_box.saturating_sub(4);

    let mut box_content: Vec<Line<'static>> = Vec::new();
    let text_display_width = unicode_width::UnicodeWidthStr::width(content);
    if text_display_width <= inner_width {
        box_content.push(Line::from(Span::styled(content.to_string(), text_style)));
    } else {
        for chunk in split_by_display_width(content, inner_width) {
            box_content.push(Line::from(Span::styled(chunk, text_style)));
        }
    }

    let box_lines = render_rounded_box(&title, box_content, max_box, border_style);
    for line in box_lines {
        lines.push(line);
    }
    if centered {
        left_pad_lines_for_centered_mode(&mut lines, width);
    }
    lines
}

/// `None` if the result lists no memories, so the plain tool row is shown.
pub(super) fn render_memory_recall_card(
    msg: &DisplayMessage,
    width: u16,
    centered: bool,
    usage_label: impl Fn() -> String,
) -> Option<Vec<Line<'static>>> {
    let mut lines: Vec<Line<'static>> = Vec::new();
    let border_style = Style::default().fg(rgb(150, 180, 255));
    let text_style = Style::default().fg(dim_color());

    let mut entries: Vec<(String, String)> = Vec::new();
    for line in msg.content.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("- [")
            && let Some(rest) = trimmed.strip_prefix("- [")
            && let Some(bracket_end) = rest.find(']')
        {
            let cat = rest[..bracket_end].to_string();
            let content = rest[bracket_end + 1..].trim();
            let content = if let Some(tag_start) = content.rfind(" [") {
                content[..tag_start].trim()
            } else {
                content
            };
            entries.push((cat, content.to_string()));
        }
    }

    if !entries.is_empty() {
        let count = entries.len();
        let tiles = group_into_tiles(entries);
        let header_text = format!(
            "🧠 recalled {} memor{} · {}",
            count,
            if count == 1 { "y" } else { "ies" },
            usage_label()
        );
        let header = Line::from(Span::styled(header_text, border_style));
        let total_width = (width.saturating_sub(4) as usize).min(120);
        let tile_lines =
            render_memory_tiles(&tiles, total_width, border_style, text_style, Some(header));
        for line in tile_lines {
            lines.push(line);
        }
        if centered {
            left_pad_lines_for_centered_mode(&mut lines, width);
        }
        return Some(lines);
    }
    None
}

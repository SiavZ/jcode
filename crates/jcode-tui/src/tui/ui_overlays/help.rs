// Purpose: Draw the help overlay and the rows its sections share.
// Invariants: Commands come before keys, and scroll is limited to the content.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_overlays/help.rs
// ├── crates/jcode-tui-render/src/chrome.rs
// ├── crates/jcode-tui-style/src/palette.rs
// ├── crates/jcode-tui-style/src/theme.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/ui_overlays.rs
// ├── crates/jcode-tui/src/tui/ui_overlays/help/commands.rs
// ├── crates/jcode-tui/src/tui/ui_overlays/help/keys.rs
// └── external: ratatui [runtime]
use super::super::{accent_color, clear_area, dim_color, rgb};
use super::set_overlay_max_scroll;
use crate::tui::TuiState;
use ratatui::{
    prelude::*,
    widgets::{Block, Borders, Paragraph},
};

#[path = "help/commands.rs"]
mod commands;
#[path = "help/keys.rs"]
mod keys;
use commands::push_command_sections;
use keys::push_key_sections;

fn section_style() -> Style {
    Style::default()
        .fg(accent_color())
        .add_modifier(Modifier::BOLD)
}

fn separator() -> Line<'static> {
    let sep_style = Style::default().fg(rgb(50, 50, 55));
    Line::from(Span::styled(
        "  ─────────────────────────────────────────────────",
        sep_style,
    ))
}

fn help_entry(cmd: &str, desc: &str) -> Line<'static> {
    let cmd_style = Style::default().fg(rgb(230, 230, 240));
    let desc_style = Style::default().fg(rgb(150, 150, 165));
    Line::from(vec![
        Span::styled("    ", Style::default()),
        Span::styled(cmd.to_string(), cmd_style),
        Span::styled("  ", Style::default()),
        Span::styled(desc.to_string(), desc_style),
    ])
}

fn key_entry(key: &str, desc: &str) -> Line<'static> {
    let key_style = Style::default().fg(rgb(200, 180, 120));
    let desc_style = Style::default().fg(rgb(150, 150, 165));
    Line::from(vec![
        Span::styled("    ", Style::default()),
        Span::styled(format!("{:<22}", key), key_style),
        Span::styled(desc.to_string(), desc_style),
    ])
}

pub(in crate::tui::ui) fn draw_help_overlay(
    frame: &mut Frame,
    area: Rect,
    scroll: usize,
    app: &dyn TuiState,
) {
    clear_area(frame, area);

    let mut lines: Vec<Line<'static>> = Vec::new();

    lines.push(Line::from(""));

    push_command_sections(&mut lines, app);

    lines.push(Line::from(""));
    lines.push(separator());
    lines.push(Line::from(""));
    push_key_sections(&mut lines, app);

    let total_lines = lines.len();
    let visible_height = area.height.saturating_sub(2) as usize;
    let max_scroll = total_lines.saturating_sub(visible_height);
    set_overlay_max_scroll(max_scroll);
    let scroll = scroll.min(max_scroll);

    let scroll_info = if total_lines > visible_height {
        let pct = if max_scroll > 0 {
            (scroll * 100) / max_scroll
        } else {
            100
        };
        format!(" {}% ", pct)
    } else {
        String::new()
    };

    let title = format!(" Help {} ", scroll_info);
    let block = Block::default()
        .title(Span::styled(
            title,
            Style::default()
                .fg(rgb(200, 200, 220))
                .add_modifier(Modifier::BOLD),
        ))
        .title_bottom(Line::from(Span::styled(
            " Esc to close · mouse wheel/j/k scroll · Space/PageUp page · /help <cmd> for details ",
            Style::default().fg(dim_color()),
        )))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(dim_color()));

    let paragraph = Paragraph::new(lines)
        .block(block)
        .scroll((scroll as u16, 0));

    frame.render_widget(paragraph, area);
}

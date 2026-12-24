// Purpose: Draw the inline picker box with its hints, header, rows and selected route notice.
// Invariants: Rows are laid out from one set of column widths, so the header lines up with the entries.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_inline_interactive.rs
// ├── crates/jcode-tui-style/src/theme.rs
// ├── crates/jcode-tui/src/tui/color_support.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/ui_inline_interactive/account_entries.rs
// ├── crates/jcode-tui/src/tui/ui_inline_interactive/hints.rs
// ├── crates/jcode-tui/src/tui/ui_inline_interactive/labels.rs
// ├── crates/jcode-tui/src/tui/ui_inline_interactive/model_suggestions.rs
// ├── crates/jcode-tui/src/tui/ui_inline_interactive/picker_columns.rs
// ├── crates/jcode-tui/src/tui/ui_inline_interactive/picker_rows.rs
// ├── crates/jcode-tui/src/tui/ui_inline_interactive/profile_sources.rs
// ├── crates/jcode-tui/src/tui/ui_inline_interactive_tests.rs
// └── external: ratatui [runtime]
#[path = "ui_inline_interactive/account_entries.rs"]
mod account_entries;
#[path = "ui_inline_interactive/hints.rs"]
mod hints;
#[path = "ui_inline_interactive/labels.rs"]
mod labels;
#[path = "ui_inline_interactive/model_suggestions.rs"]
mod model_suggestions;
#[path = "ui_inline_interactive/picker_columns.rs"]
mod picker_columns;
#[path = "ui_inline_interactive/picker_rows.rs"]
mod picker_rows;
#[path = "ui_inline_interactive/profile_sources.rs"]
mod profile_sources;

use super::{TuiState, dim_color};
use crate::tui::color_support::rgb;
use hints::model_picker_top_hint;
use labels::{selected_route_notice_text, truncate_display};
pub(super) use model_suggestions::model_suggestion_lines;
use picker_columns::{fit_picker_columns, picker_header_count_str, picker_render_width};
use picker_rows::{picker_header_spans, picker_row_line};
pub(super) use profile_sources::agent_profile_source_lines;
use ratatui::prelude::*;
use ratatui::widgets::{Block, BorderType, Borders, Paragraph};

#[cfg(test)]
use account_entries::{
    account_picker_entry_title, account_picker_shows_provider_badge, account_priority_color,
};
#[cfg(test)]
use labels::{
    api_method_display, display_width, pad_left_display, picker_entry_display_name,
    picker_row_marker, route_detail_display_text, route_detail_is_limited, route_method_display,
};

pub(super) fn format_elapsed(secs: f32) -> String {
    if secs >= 3600.0 {
        let hours = (secs / 3600.0) as u32;
        let mins = ((secs % 3600.0) / 60.0) as u32;
        format!("{}h {}m", hours, mins)
    } else if secs >= 60.0 {
        let mins = (secs / 60.0) as u32;
        let s = (secs % 60.0) as u32;
        format!("{}m {}s", mins, s)
    } else {
        format!("{}s", secs as u32)
    }
}

pub(super) fn draw_inline_interactive(frame: &mut Frame, app: &dyn TuiState, area: Rect) {
    let picker = match app.inline_interactive_state() {
        Some(p) => p,
        None => return,
    };

    let height = area.height as usize;
    let width = area.width as usize;
    if height <= 2 || width <= 2 {
        return;
    }
    if picker.is_agent_profile_sources() {
        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(rgb(85, 85, 110)));
        let inner = block.inner(area);
        frame.render_widget(block, area);
        frame.render_widget(
            Paragraph::new(agent_profile_source_lines(
                picker,
                inner.height as usize,
                inner.width as usize,
            )),
            inner,
        );
        return;
    }

    let selected = picker.selected;
    let total = picker.entries.len();
    let filtered_count = picker.filtered.len();
    let count_str = picker_header_count_str(filtered_count, total);

    let content_width = picker_render_width(picker, width.saturating_sub(2)).max(1);
    let outer_width = content_width.saturating_add(2).min(width);
    let horizontal_offset = if app.centered_mode() {
        area.width.saturating_sub(outer_width as u16) / 2
    } else {
        0
    };

    // Hotkey hint sits ABOVE the picker box (outside its border) so the
    // shortcuts are always visible without competing with the column headers.
    let keybind_hint = model_picker_top_hint(picker);
    let hint_rows: u16 = if keybind_hint.is_some() && area.height > 3 {
        1
    } else {
        0
    };
    if let Some(hint) = keybind_hint.filter(|_| hint_rows == 1) {
        // The hint lives outside the box, so it may use the full available
        // width rather than the (often narrow) intrinsic box width. This keeps
        // the favorites/default shortcuts visible even for short model lists.
        let hint_area = Rect {
            x: area.x,
            y: area.y,
            width: area.width,
            height: 1,
        };
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                truncate_display(hint, area.width.saturating_sub(1) as usize),
                Style::default().fg(rgb(120, 120, 150)).italic(),
            ))),
            hint_area,
        );
    }

    let render_area = Rect {
        x: area.x + horizontal_offset,
        y: area.y + hint_rows,
        width: outer_width as u16,
        height: area.height.saturating_sub(hint_rows),
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(rgb(85, 85, 110)))
        .style(Style::default().bg(rgb(18, 18, 26)));
    frame.render_widget(block.clone(), render_area);

    let inner = block.inner(render_area);
    if inner.height == 0 || inner.width == 0 {
        return;
    }

    let height = inner.height as usize;
    let width = inner.width as usize;

    let columns = fit_picker_columns(picker, &count_str, width);
    let header_spans = picker_header_spans(picker, &columns, &count_str);

    let selected_route_notice = picker
        .filtered
        .get(selected)
        .and_then(|entry_idx| picker.entries.get(*entry_idx))
        .and_then(|entry| selected_route_notice_text(picker, entry.active_option()));

    let mut lines: Vec<Line> = Vec::new();
    lines.push(jcode_tui_render::truncate_line_with_ellipsis_to_width(
        &Line::from(header_spans),
        width,
    ));
    if let Some((notice, warning)) = selected_route_notice.as_ref() {
        let notice_width = width.saturating_sub(1);
        lines.push(Line::from(Span::styled(
            format!(" {}", truncate_display(notice.as_str(), notice_width)),
            if *warning {
                Style::default().fg(rgb(210, 150, 110)).italic()
            } else {
                Style::default().fg(dim_color()).italic()
            },
        )));
    }

    if picker.filtered.is_empty() {
        lines.push(Line::from(Span::styled(
            if picker.is_loading_model_picker() {
                "   Loading models…"
            } else {
                "   no matches"
            },
            Style::default().fg(dim_color()).italic(),
        )));
        frame.render_widget(Paragraph::new(lines), inner);
        return;
    }

    let list_header_lines = 1 + usize::from(selected_route_notice.is_some());
    let list_height = height.saturating_sub(list_header_lines);
    if list_height == 0 {
        frame.render_widget(Paragraph::new(lines), inner);
        return;
    }

    let half = list_height / 2;
    let start = if selected <= half {
        0
    } else if selected + list_height - half > filtered_count {
        filtered_count.saturating_sub(list_height)
    } else {
        selected - half
    };
    let end = (start + list_height).min(filtered_count);

    for vi in start..end {
        let model_idx = picker.filtered[vi];
        let entry = &picker.entries[model_idx];
        let is_row_selected = vi == selected;
        lines.push(picker_row_line(picker, entry, is_row_selected, &columns));
    }

    frame.render_widget(Paragraph::new(lines), inner);
}

#[cfg(test)]
#[path = "ui_inline_interactive_tests.rs"]
mod tests;

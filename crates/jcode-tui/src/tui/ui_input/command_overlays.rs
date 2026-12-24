// Purpose: Draw the command suggestion and prompt history search overlays beside the composer.
// Invariants: Overlays stay inside the terminal area and move above the composer when there is no room below.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_input/command_overlays.rs
// ├── crates/jcode-tui-style/src/theme.rs
// ├── crates/jcode-tui/src/tui/color_support.rs
// ├── crates/jcode-tui/src/tui/inline_picker/schema.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/ui_inline_interactive.rs
// ├── crates/jcode-tui/src/tui/ui_input/command_suggestions.rs
// ├── crates/jcode-tui/src/tui/ui_input/composer_mode.rs
// ├── crates/jcode-tui/src/tui/ui_input_suggestion_geometry.rs
// └── external: ratatui [runtime]
use super::super::{TuiState, dim_color};
use super::command_suggestions::command_suggestion_lines;
use super::composer_mode::command_suggestions_active;
use super::suggestion_geometry::command_suggestions_overlay_rect;
use crate::tui::color_support::rgb;
use ratatui::prelude::*;
use ratatui::widgets::Paragraph;

/// Draw overlay rows, cutting each one with an ellipsis at the right edge.
fn render_overlay_rows(frame: &mut Frame, lines: &[Line<'static>], rect: Rect) {
    let rows: Vec<Line<'static>> = lines
        .iter()
        .map(|line| {
            jcode_tui_render::truncate_line_with_ellipsis_to_width(line, usize::from(rect.width))
        })
        .collect();
    frame.render_widget(ratatui::widgets::Clear, rect);
    frame.render_widget(Paragraph::new(rows), rect);
}

/// Draw the Ctrl+R reverse prompt-history search overlay. Reuses the
/// command-palette positioning: floats below (or above) the input without
/// reserving layout height. Shows the query line plus the match list with the
/// selected row highlighted.
pub(in super::super) fn draw_prompt_history_search_overlay(
    frame: &mut Frame,
    app: &dyn TuiState,
    area: Rect,
) {
    let Some(view) = app.prompt_history_search() else {
        return;
    };
    const VISIBLE_LIMIT: usize = 8;
    // Size the match window from the rows that fit below the query line, so a
    // short terminal never cuts off the selected match.
    let wanted_rows = 1 + view.matches.len().clamp(1, VISIBLE_LIMIT);
    let Some(rect) = command_suggestions_overlay_rect(area, wanted_rows as u16, frame.area())
    else {
        return;
    };
    let visible_limit = usize::from(rect.height).saturating_sub(1).max(1);

    let accent = Style::default().fg(rgb(255, 213, 128));
    let dim = Style::default().fg(dim_color());
    let normal = Style::default().fg(rgb(128, 203, 196));

    let mut lines: Vec<Line<'static>> = Vec::new();
    lines.push(Line::from(vec![
        Span::styled("(history search) ", dim),
        Span::styled(view.query.clone(), accent),
        Span::styled("█", accent),
        Span::styled(
            "  ↑↓ select · ↵ insert · Esc cancel",
            Style::default().fg(dim_color()),
        ),
    ]));

    if view.matches.is_empty() {
        if view.query.trim().is_empty() {
            lines.push(Line::from(Span::styled("  type to search history", dim)));
        } else {
            lines.push(Line::from(Span::styled("  no matches", dim)));
        }
    } else {
        // Keep the selected row inside the visible window.
        let window_start = view
            .selected
            .saturating_sub(visible_limit - 1)
            .min(view.matches.len().saturating_sub(visible_limit));
        let visible = view
            .matches
            .iter()
            .enumerate()
            .skip(window_start)
            .take(visible_limit);
        for (index, preview) in visible {
            let is_selected = index == view.selected;
            let marker = if is_selected { "▸ " } else { "  " };
            let style = if is_selected { accent } else { normal };
            let mut spans = vec![
                Span::styled(marker.to_string(), style),
                Span::styled(preview.clone(), style),
            ];
            if index == window_start + visible_limit - 1
                && view.matches.len() > window_start + visible_limit
            {
                spans.push(Span::styled(
                    format!(
                        "  +{} more",
                        view.matches.len() - (window_start + visible_limit)
                    ),
                    dim,
                ));
            }
            lines.push(Line::from(spans));
        }
    }

    let Some(rect) = command_suggestions_overlay_rect(area, lines.len() as u16, frame.area())
    else {
        return;
    };
    lines.truncate(rect.height as usize);
    render_overlay_rows(frame, &lines, rect);
}

/// Draw the command-suggestion popover as a late overlay pass.
///
/// Called after the chunked layout (and info widgets) have rendered so the
/// palette floats over existing rows instead of reserving layout height.
pub(in super::super) fn draw_command_suggestions_overlay(
    frame: &mut Frame,
    app: &dyn TuiState,
    area: Rect,
) {
    if let Some(picker) = app.inline_interactive_state()
        && picker.kind == crate::tui::PickerKind::Model
    {
        // Use the command palette surface, not a separate bordered picker.
        // Keep it above the composer and size the window before building rows
        // so the selected model remains visible even on short terminals.
        let height = area.y.saturating_sub(frame.area().y);
        let lines = if picker.is_agent_profile_sources() {
            super::super::inline_interactive_ui::agent_profile_source_lines(
                picker,
                height as usize,
                area.width as usize,
            )
        } else {
            super::super::inline_interactive_ui::model_suggestion_lines(picker, height as usize)
        };
        if !lines.is_empty() && area.width > 0 {
            let rect = Rect::new(
                area.x,
                area.y - lines.len() as u16,
                area.width,
                lines.len() as u16,
            );
            render_overlay_rows(frame, &lines, rect);
        }
        return;
    }
    let suggestions = app.command_suggestions();
    if !command_suggestions_active(app, &suggestions) {
        return;
    }
    let mut lines = command_suggestion_lines(app, &suggestions);
    let Some(rect) = command_suggestions_overlay_rect(area, lines.len() as u16, frame.area())
    else {
        return;
    };
    lines.truncate(rect.height as usize);
    if app.centered_mode() {
        lines = lines
            .into_iter()
            .map(|l| l.alignment(Alignment::Center))
            .collect();
    }
    render_overlay_rows(frame, &lines, rect);
}

/// Extract the slash-command portion of the typed input that should be matched
/// against suggestion command tokens for highlighting purposes.
pub(super) fn command_suggestion_needle(input: &str) -> Option<String> {
    let trimmed = input.trim_start();
    if !trimmed.starts_with('/') {
        return None;
    }
    Some(trimmed.to_string())
}

/// Blend a palette color toward white to emphasize a matched character while
/// keeping its original hue.
pub(crate) fn brighten_command_color(color: Option<Color>) -> Color {
    match color {
        Some(Color::Rgb(r, g, b)) => {
            let lift = |c: u8| -> u8 { c.saturating_add((255 - c) / 2) };
            rgb(lift(r), lift(g), lift(b))
        }
        _ => rgb(255, 255, 255),
    }
}

/// Blend a palette color toward black so unmatched characters recede.
pub(crate) fn dim_command_color(color: Option<Color>) -> Color {
    match color {
        Some(Color::Rgb(r, g, b)) => rgb(r / 2, g / 2, b / 2),
        other => other.unwrap_or_else(dim_color),
    }
}

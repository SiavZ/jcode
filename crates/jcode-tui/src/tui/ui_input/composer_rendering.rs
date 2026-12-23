// Purpose: Draw the prompt, wrapped input, inline hints, voice preview, selection and cursor.
// Invariants: Login secrets are drawn as mask characters, and drawing stays inside the composer area.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_input/composer_rendering.rs
// ├── crates/jcode-tui-core/src/copy_selection.rs
// ├── crates/jcode-tui-style/src/theme.rs
// ├── crates/jcode-tui-visual-debug/src/capture.rs
// ├── crates/jcode-tui/src/tui/color_support.rs
// ├── crates/jcode-tui/src/tui/core.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/send_mode_indicator.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── crates/jcode-tui/src/tui/ui/selection_highlight.rs
// ├── crates/jcode-tui/src/tui/ui_input/composer_metrics.rs
// ├── crates/jcode-tui/src/tui/ui_input/composer_mode.rs
// ├── crates/jcode-tui/src/tui/ui_input/input_wrapping.rs
// ├── crates/jcode-tui/src/tui/ui_input/queued_messages.rs
// ├── crates/jcode-tui/src/tui/ui_input/voice_preview.rs
// ├── crates/jcode-tui/src/tui/visual_debug.rs
// └── external: ratatui [runtime]
use super::super::selection_highlight::highlight_line_selection;
use super::super::visual_debug::{self, FrameCaptureBuilder};
use super::super::{TuiState, accent_color, dim_color};
use super::composer_metrics::{input_prompt, input_prompt_len, send_mode_reserved_width};
use super::composer_mode::{
    command_suggestions_active, composer_mode, shell_mode_color, shell_mode_hint,
};
use super::input_wrapping::{
    cursor_col_for_segment, input_copy_snapshot_parts, wrap_input_segments,
    wrap_input_text_with_ghost,
};
use super::queued_messages::pending_prompt_count;
use super::send_mode_indicator::draw_send_mode_indicator;
use super::voice_preview::{voice_ghost, voice_waveform_line};
use crate::tui::color_support::rgb;
use ratatui::prelude::*;
use ratatui::widgets::Paragraph;

/// Mask an API key being typed or pasted into the login composer while
/// keeping cursor byte alignment valid for UTF-8 rendering.
fn mask_secret_input_for_display(input: &str, cursor_pos: usize) -> (String, usize) {
    let clamped = cursor_pos.min(input.len());
    let mut masked = String::with_capacity(input.len() * 3);
    let mut new_cursor = None;
    for (byte_idx, ch) in input.char_indices() {
        if new_cursor.is_none() && byte_idx >= clamped {
            new_cursor = Some(masked.len());
        }
        if ch == '\n' {
            masked.push('\n');
        } else {
            masked.push('•');
        }
    }
    let cursor = new_cursor.unwrap_or(masked.len());
    (masked, cursor)
}

/// Text hint shown on the row above the composer, if any. Voice previews are
/// handled separately because they render a waveform instead of text.
pub(in super::super) fn composer_text_hint(app: &dyn TuiState) -> Option<(&'static str, Color)> {
    if app.voice_composer_preview().is_some() {
        return None;
    }
    if let Some(hint) = app.login_input_hint() {
        return Some((hint, accent_color()));
    }
    let input_text = app.input();
    if command_suggestions_active(app, &app.command_suggestions()) {
        return None;
    }
    let mode = composer_mode(input_text, app.is_remote_mode());
    if let Some(hint) = shell_mode_hint(mode) {
        return Some((hint, shell_mode_color()));
    }
    if app.next_prompt_new_session_armed() {
        return Some(("  ↗ Next prompt opens a new session", rgb(120, 200, 255)));
    }
    None
}

/// Queue/send-now hint rendered inline on the composer's last row, right
/// aligned next to the send-mode indicator (only when it fits).
fn composer_inline_queue_hint(app: &dyn TuiState) -> Option<&'static str> {
    if !app.is_processing() || app.input().is_empty() || app.login_input_hint().is_some() {
        return None;
    }
    if app.voice_composer_preview().is_some()
        || command_suggestions_active(app, &app.command_suggestions())
    {
        return None;
    }
    if composer_mode(app.input(), app.is_remote_mode()).is_shell() {
        return None;
    }
    Some(if app.queue_mode() {
        "Ctrl/Cmd+Enter to send now"
    } else {
        "Ctrl/Cmd+Enter to queue"
    })
}

pub(in super::super) fn draw_input(
    frame: &mut Frame,
    app: &dyn TuiState,
    area: Rect,
    next_prompt: usize,
    debug_capture: &mut Option<FrameCaptureBuilder>,
) -> Option<Position> {
    let input_text = app.input();
    let cursor_pos = app.cursor_pos();

    let (prompt_char, caret_color) = input_prompt(app);
    let num_str = format!("{}", next_prompt);
    let prompt_len = input_prompt_len(app, next_prompt);
    let reserved_width = send_mode_reserved_width(app);
    let line_width = (area.width as usize).saturating_sub(prompt_len + reserved_width);

    if line_width == 0 {
        return None;
    }

    let voice_preview = app.voice_composer_preview();
    let masked_secret = if app.login_input_is_secret()
        && !input_text.is_empty()
        && !input_text.trim_start().starts_with('/')
    {
        Some(mask_secret_input_for_display(input_text, cursor_pos))
    } else {
        None
    };
    let (display_input_text, display_cursor_pos) = match masked_secret.as_ref() {
        Some((masked, pos)) => (masked.as_str(), *pos),
        None => (input_text, cursor_pos),
    };
    let (all_lines, cursor_line, cursor_col) = wrap_input_text_with_ghost(
        display_input_text,
        display_cursor_pos,
        line_width,
        &num_str,
        prompt_char,
        caret_color,
        prompt_len,
        &|kind, number| app.input_has_attachment(kind, number),
        voice_ghost(voice_preview.as_ref()),
    );

    let mut lines: Vec<Line> = Vec::new();
    let mut hint_shown = false;
    let mut hint_line: Option<String> = None;
    if let Some(preview) = voice_preview.as_ref() {
        hint_shown = true;
        let line = voice_waveform_line(preview, area.width as usize);
        hint_line = Some(line.spans.iter().map(|s| s.content.as_ref()).collect());
        lines.push(line);
    } else if let Some((hint, color)) = composer_text_hint(app) {
        hint_shown = true;
        hint_line = Some(hint.trim().to_string());
        // With messages queued, the queue preview owns the left of this row
        // and the hint moves to the right edge.
        let mut line = Line::from(Span::styled(hint, Style::default().fg(color)));
        if pending_prompt_count(app) > 0 {
            line = Line::from(Span::styled(
                format!("{} ", hint.trim()),
                Style::default().fg(color),
            ))
            .alignment(Alignment::Right);
        }
        lines.push(line);
    }

    if let Some(capture) = debug_capture {
        capture.rendered_text.input_area = display_input_text.to_string();
        if let Some(hint) = &hint_line {
            capture.rendered_text.input_hint = Some(hint.clone());
        }
        visual_debug::check_shift_enter_anomaly(
            capture,
            app.is_processing(),
            display_input_text,
            hint_shown,
        );
    }

    let suggestions_offset = lines.len();
    let total_input_lines = all_lines.len();
    let visible_height = area.height as usize;

    let scroll_offset = if let Some(scroll) = app.input_drag_scroll_offset() {
        // Selection scrolling is independent of the editing caret.
        let available = visible_height.saturating_sub(suggestions_offset).max(1);
        scroll.min(total_input_lines.saturating_sub(available))
    } else if total_input_lines + suggestions_offset <= visible_height {
        0
    } else {
        let available_for_input = visible_height.saturating_sub(suggestions_offset);
        if cursor_line < available_for_input {
            0
        } else {
            cursor_line.saturating_sub(available_for_input.saturating_sub(1))
        }
    };

    for line in all_lines.into_iter().skip(scroll_offset) {
        lines.push(line);
        if lines.len() >= visible_height {
            break;
        }
    }
    let visible_input_rows = lines.len().saturating_sub(suggestions_offset);

    let centered = app.centered_mode();

    // Register the composer's visible rows with the shared copy-selection
    // machinery so mouse drags can select and copy the text being typed
    // (issue #430). The prompt prefix / continuation indent is excluded via
    // per-row left margins, so hit-testing and the copied text only ever
    // cover the typed text, never the prompt decoration.
    if visible_input_rows > 0 {
        // The displayed text, not the input: a masked API key must copy as its mask.
        let (wrapped_plain, raw_plain, line_map) =
            input_copy_snapshot_parts(display_input_text, line_width);
        let left_margins: Vec<u16> = (0..visible_input_rows)
            .map(|rel| {
                let abs = scroll_offset + rel;
                let text_width = wrapped_plain
                    .get(abs)
                    .map(|text| unicode_width::UnicodeWidthStr::width(text.as_str()))
                    .unwrap_or(0);
                let mut margin = prompt_len;
                if centered {
                    margin += (area.width as usize).saturating_sub(prompt_len + text_width) / 2;
                }
                margin.min(area.width as usize) as u16
            })
            .collect();
        let input_rows_area = Rect::new(
            area.x,
            area.y.saturating_add(suggestions_offset as u16),
            area.width,
            visible_input_rows as u16,
        );
        super::super::record_input_copy_snapshot(
            wrapped_plain,
            raw_plain,
            line_map,
            scroll_offset,
            scroll_offset + visible_input_rows,
            input_rows_area,
            &left_margins,
        );
    }

    // Highlight the editable composer selection (double/triple click, drag,
    // Shift+arrows). It is a byte range into the input, mapped onto each
    // wrapped row so it follows soft wraps and multi-line drafts.
    let input_selection = app.input_selection_range();
    if let Some((sel_start, sel_end)) = input_selection {
        let sel_start = crate::tui::core::byte_offset_to_char_index(input_text, sel_start);
        let sel_end = crate::tui::core::byte_offset_to_char_index(input_text, sel_end);
        let segments = wrap_input_segments(input_text, line_width);
        for rel in 0..visible_input_rows {
            let Some(segment) = segments.get(scroll_offset + rel) else {
                continue;
            };
            let lo = sel_start.max(segment.start_char);
            let hi = sel_end.min(segment.end_char);
            if lo >= hi {
                continue;
            }
            if let Some(line) = lines.get_mut(suggestions_offset + rel) {
                let start_col = prompt_len + cursor_col_for_segment(segment, lo);
                let end_col = prompt_len + cursor_col_for_segment(segment, hi);
                *line = highlight_line_selection(line, start_col, end_col);
            }
        }
    }

    // Highlight an active copy selection over the composer text, mirroring the
    // chat/side-pane selection rendering. Columns are selection-space (typed
    // text only), so shift them right by the prompt width for display. While a
    // mouse drag is mirrored into the editable selection above, that one wins
    // so the composer never shows two competing highlights.
    if let Some(range) = app.copy_selection_range().filter(|range| {
        input_selection.is_none()
            && range.start.pane == crate::tui::CopySelectionPane::Input
            && range.end.pane == crate::tui::CopySelectionPane::Input
    }) {
        let (start, end) = if (range.start.abs_line, range.start.column)
            <= (range.end.abs_line, range.end.column)
        {
            (range.start, range.end)
        } else {
            (range.end, range.start)
        };
        for rel in 0..visible_input_rows {
            let abs = scroll_offset + rel;
            if abs < start.abs_line || abs > end.abs_line {
                continue;
            }
            if let Some(line) = lines.get_mut(suggestions_offset + rel) {
                let start_col = if abs == start.abs_line {
                    prompt_len + start.column
                } else {
                    prompt_len
                };
                let end_col = if abs == end.abs_line {
                    prompt_len + end.column
                } else {
                    line.width()
                };
                *line = highlight_line_selection(line, start_col, end_col);
            }
        }
    }

    let paragraph = if centered {
        Paragraph::new(
            lines
                .iter()
                .map(|l| l.clone().alignment(Alignment::Center))
                .collect::<Vec<_>>(),
        )
    } else {
        Paragraph::new(lines.clone())
    };
    frame.render_widget(paragraph, area);

    let cursor_screen_line = cursor_line.saturating_sub(scroll_offset) + suggestions_offset;
    let cursor_y = area.y + (cursor_screen_line as u16).min(area.height.saturating_sub(1));

    let cursor_x = if centered {
        let actual_line_width = lines
            .get(cursor_screen_line)
            .map(|l| l.width())
            .unwrap_or(prompt_len);
        let center_offset = (area.width as usize).saturating_sub(actual_line_width) / 2;
        let cursor_offset = prompt_len + cursor_col;
        area.x + center_offset as u16 + cursor_offset as u16
    } else {
        area.x + prompt_len as u16 + cursor_col as u16
    };

    let cursor = Position::new(cursor_x, cursor_y);
    if let Some(hint) = composer_inline_queue_hint(app).filter(|_| !centered && area.height > 0) {
        let row = (area.height as usize - 1).min(lines.len().saturating_sub(1));
        let used = lines.get(row).map(|l| l.width()).unwrap_or(0);
        let hint_w = unicode_width::UnicodeWidthStr::width(hint) + 2;
        let reserved = send_mode_reserved_width(app);
        let total = area.width as usize;
        if row == area.height as usize - 1 && used + hint_w + reserved <= total {
            let hint_area = Rect::new(area.x, area.y + row as u16, (total - reserved) as u16, 1);
            frame.render_widget(
                Paragraph::new(Line::from(Span::styled(
                    format!("{hint} "),
                    Style::default().fg(dim_color()),
                )))
                .alignment(Alignment::Right),
                hint_area,
            );
        }
    }
    draw_send_mode_indicator(frame, app, area);
    if app.input_drag_scroll_offset().is_some() {
        return None;
    }
    if !super::super::secondary_render_active() {
        frame.set_cursor_position(cursor);
    }
    Some(cursor)
}

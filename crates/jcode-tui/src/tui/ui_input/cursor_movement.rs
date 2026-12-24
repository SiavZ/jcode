// Purpose: Map mouse positions and vertical cursor keys to byte offsets in the composer input.
// Invariants: Results always fall on character boundaries of the input text.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_input/cursor_movement.rs
// ├── crates/jcode-tui/src/tui/core.rs
// ├── crates/jcode-tui/src/tui/layout_utils.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/ui_input/composer_metrics.rs
// ├── crates/jcode-tui/src/tui/ui_input/input_wrapping.rs
// ├── external: ratatui [runtime]
// └── external: unicode_width [runtime]
use super::super::TuiState;
use super::composer_metrics::{
    input_hint_line_height, input_prompt_len, input_scroll_offset, send_mode_reserved_width,
};
use super::input_wrapping::{
    char_offset_for_clicked_column, cursor_col_for_segment, input_with_ghost, wrap_input_segments,
};
use super::voice_preview::voice_ghost;
use crate::tui::layout_utils;
use ratatui::prelude::*;

pub(crate) fn input_cursor_pos_from_screen(
    app: &dyn TuiState,
    area: Rect,
    next_prompt: usize,
    column: u16,
    row: u16,
) -> Option<usize> {
    if !layout_utils::point_in_rect(column, row, area) {
        return None;
    }

    let input_text = app.input();
    let reserved_width = send_mode_reserved_width(app);
    let prompt_len = input_prompt_len(app, next_prompt);
    let line_width = (area.width as usize).saturating_sub(prompt_len + reserved_width);
    if line_width == 0 {
        return Some(app.cursor_pos().min(input_text.len()));
    }

    // Map the text as drawn: dictated ghost text widens and wraps the rows.
    let preview = app.voice_composer_preview();
    let ghost = voice_ghost(preview.as_ref()).map(|(text, _)| text);
    let wrapped_lines = wrap_input_segments(&input_with_ghost(input_text, ghost), line_width);
    let hint_lines = input_hint_line_height(app) as usize;
    let visible_height = area.height as usize;
    let total_input_lines = wrapped_lines.len().max(1);

    let cursor_char_pos = crate::tui::core::byte_offset_to_char_index(input_text, app.cursor_pos());
    let cursor_line = wrapped_lines
        .iter()
        .position(|segment| {
            cursor_char_pos >= segment.start_char && cursor_char_pos <= segment.end_char
        })
        .unwrap_or_else(|| wrapped_lines.len().saturating_sub(1));
    let scroll_offset = input_scroll_offset(
        app,
        total_input_lines,
        cursor_line,
        hint_lines,
        visible_height,
    );

    let screen_line = row.saturating_sub(area.y) as usize;
    if screen_line < hint_lines {
        return None;
    }

    let max_visible_input_lines = visible_height.saturating_sub(hint_lines).max(1);
    let input_screen_line = screen_line.saturating_sub(hint_lines);
    let line_index = (scroll_offset
        + input_screen_line.min(max_visible_input_lines.saturating_sub(1)))
    .min(wrapped_lines.len().saturating_sub(1));
    let segment = &wrapped_lines[line_index];

    let actual_line_width = prompt_len + segment.display_width;
    let text_start_x = if app.centered_mode() {
        let center_offset = (area.width as usize).saturating_sub(actual_line_width) / 2;
        area.x as usize + center_offset + prompt_len
    } else {
        area.x as usize + prompt_len
    };
    let target_col = column.saturating_sub(text_start_x as u16) as usize;
    let char_offset =
        char_offset_for_clicked_column(&segment.text, target_col, segment.display_width);
    let char_index = segment.start_char + char_offset;

    Some(crate::tui::core::char_index_to_byte_offset(
        input_text, char_index,
    ))
}

/// Move the cursor one *visual* (wrapped) row up (`delta = -1`) or down
/// (`delta = 1`) within the composer, keeping the display column.
///
/// Returns the new byte offset, or `None` when the cursor is already on the
/// first/last visual row (so callers can fall through to prompt history).
pub(crate) fn visual_line_move(
    input: &str,
    cursor_pos: usize,
    line_width: usize,
    delta: isize,
) -> Option<usize> {
    use unicode_width::UnicodeWidthChar;

    if line_width == 0 {
        return None;
    }
    let cursor_char_pos = crate::tui::core::byte_offset_to_char_index(input, cursor_pos);
    let segments = wrap_input_segments(input, line_width);
    if segments.len() < 2 {
        return None;
    }
    let current = segments
        .iter()
        .position(|s| cursor_char_pos >= s.start_char && cursor_char_pos <= s.end_char)?;
    let target_idx = current.checked_add_signed(delta)?;
    let target = segments.get(target_idx)?;
    let col = cursor_col_for_segment(&segments[current], cursor_char_pos);

    // Walk the target row to the same display column.
    let mut display = 0usize;
    let mut chars_in = 0usize;
    for ch in target.text.chars() {
        if display >= col {
            break;
        }
        display += ch.width().unwrap_or(0);
        chars_in += 1;
    }
    Some(crate::tui::core::char_index_to_byte_offset(
        input,
        target.start_char + chars_in,
    ))
}

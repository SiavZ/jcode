// Purpose: Measure the composer prompt, hint rows, reserved width and wrapped line count.
// Invariants: Layout and drawing use the same measurements, so the reserved height matches the drawn rows.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_input/composer_metrics.rs
// ├── crates/jcode-tui-style/src/theme.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/send_mode_indicator.rs
// ├── crates/jcode-tui/src/tui/ui_input/composer_mode.rs
// ├── crates/jcode-tui/src/tui/ui_input/input_wrapping.rs
// ├── crates/jcode-tui/src/tui/ui_input/voice_preview.rs
// └── external: ratatui [runtime]
use super::super::{TuiState, accent_color, queued_color, user_color};
use super::composer_mode::{
    command_suggestions_active, composer_mode, shell_mode_color, shell_mode_hint,
};
use super::input_wrapping::wrap_input_text_with_ghost;
use super::send_mode_indicator::send_mode_indicator;
use super::voice_preview::voice_ghost;
use ratatui::prelude::*;

pub(in super::super) fn input_hint_line_height(app: &dyn TuiState) -> u16 {
    if app.login_input_hint().is_some() || app.voice_composer_preview().is_some() {
        return 1;
    }
    // Command suggestions render as an overlay (see
    // `draw_command_suggestions_overlay`) and intentionally reserve no layout
    // height: opening the palette must not move the transcript or footer.
    if command_suggestions_active(app, &app.command_suggestions()) {
        return 0;
    }
    let mode = composer_mode(app.input(), app.is_remote_mode());

    u16::from(shell_mode_hint(mode).is_some() || app.next_prompt_new_session_armed())
}

pub(super) fn send_mode_reserved_width(app: &dyn TuiState) -> usize {
    let (icon, _) = send_mode_indicator(app);
    if icon.is_empty() {
        0
    } else {
        unicode_width::UnicodeWidthStr::width(icon) + 1
    }
}

pub(super) fn input_prompt(app: &dyn TuiState) -> (&'static str, Color) {
    if app.login_input_hint().is_some() {
        return (" login> ", accent_color());
    }
    let mode = composer_mode(app.input(), app.is_remote_mode());
    if mode.is_shell() {
        ("$ ", shell_mode_color())
    } else if app.is_processing() {
        ("… ", queued_color())
    } else if app.active_skill().is_some() {
        ("» ", accent_color())
    } else {
        ("> ", user_color())
    }
}

pub(crate) fn input_prompt_len(app: &dyn TuiState, next_prompt: usize) -> usize {
    let (prompt_char, _) = input_prompt(app);
    next_prompt.to_string().chars().count() + prompt_char.chars().count()
}

pub(crate) fn next_input_prompt_number(app: &dyn TuiState) -> usize {
    app.compacted_hidden_user_prompts()
        .saturating_add(app.display_user_message_count())
        .saturating_add(1)
}

pub(in super::super) fn wrapped_input_line_count(
    app: &dyn TuiState,
    area_width: u16,
    next_prompt: usize,
) -> usize {
    let reserved_width = send_mode_reserved_width(app);
    let prompt_len = input_prompt_len(app, next_prompt);
    let line_width = (area_width as usize).saturating_sub(prompt_len + reserved_width);
    if line_width == 0 {
        return 1;
    }

    let num_str = next_prompt.to_string();
    let (prompt_char, caret_color) = input_prompt(app);
    let preview = app.voice_composer_preview();
    let (lines, _, _) = wrap_input_text_with_ghost(
        app.input(),
        app.cursor_pos(),
        line_width,
        &num_str,
        prompt_char,
        caret_color,
        prompt_len,
        &|kind, number| app.input_has_attachment(kind, number),
        voice_ghost(preview.as_ref()),
    );
    lines.len().max(1)
}

/// The usable text width of one composer row, i.e. the width used by
/// `wrap_input_segments` when the composer is rendered into `area_width`.
/// Returns `None` when there is no room for text.
pub(crate) fn composer_line_width(
    app: &dyn TuiState,
    area_width: u16,
    next_prompt: usize,
) -> Option<usize> {
    let prompt_len = input_prompt_len(app, next_prompt);
    let reserved = send_mode_reserved_width(app);
    let width = (area_width as usize).saturating_sub(prompt_len + reserved);
    (width > 0).then_some(width)
}

/// First wrapped input row on screen. Drawing and click mapping both use it,
/// so a click always lands on the row the user sees.
pub(super) fn input_scroll_offset(
    app: &dyn TuiState,
    total_lines: usize,
    cursor_line: usize,
    hint_lines: usize,
    visible_height: usize,
) -> usize {
    let available = visible_height.saturating_sub(hint_lines);
    if let Some(scroll) = app.input_drag_scroll_offset() {
        // Selection scrolling is independent of the editing caret.
        scroll.min(total_lines.saturating_sub(available.max(1)))
    } else if total_lines + hint_lines <= visible_height || cursor_line < available {
        0
    } else {
        cursor_line.saturating_sub(available.saturating_sub(1))
    }
}

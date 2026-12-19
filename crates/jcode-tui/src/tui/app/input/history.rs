// Purpose: Move the caret across wrapped lines or recall prompt history.
// Invariants: Use visual line geometry when available and restore the current draft after history traversal.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/input/history.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/completion_autocomplete.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/preview.rs
// ├── crates/jcode-tui/src/tui/app/input_images.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_undo.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── crates/jcode-tui/src/tui/ui_input.rs
// └── external: crossterm [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/input/history.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/input_key_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_image_provenance.rs
// └── crates/jcode-tui/src/tui/app/tests/input_text_selection/remote_selection.rs
use super::*;

fn visible_prompt_history(app: &mut App) -> Vec<String> {
    app.merged_prompt_history()
}

fn byte_offset_for_line_column(
    input: &str,
    line_start: usize,
    line_end: usize,
    column: usize,
) -> usize {
    let mut offset = line_end;
    for (idx, (byte_offset, _)) in input[line_start..line_end].char_indices().enumerate() {
        if idx == column {
            offset = line_start + byte_offset;
            break;
        }
    }
    offset
}

pub(in crate::tui::app) fn handle_multiline_input_navigation(
    app: &mut App,
    code: KeyCode,
    modifiers: KeyModifiers,
) -> bool {
    if !modifiers.is_empty() || !matches!(code, KeyCode::Up | KeyCode::Down) {
        return false;
    }

    // Prefer true visual-row movement: with soft wrapping a single logical
    // line can occupy several rows, and Up/Down should follow what the user
    // sees. Falls through to history recall at the first/last visual row.
    if let Some(target) = visual_line_move_in_composer(app, code) {
        app.cursor_pos = target;
        return true;
    }

    if !app.input.contains('\n') {
        return false;
    }

    let input = app.input.as_str();
    let cursor = app.cursor_pos.min(input.len());
    let line_start = input[..cursor].rfind('\n').map(|idx| idx + 1).unwrap_or(0);
    let line_end = input[cursor..]
        .find('\n')
        .map(|idx| cursor + idx)
        .unwrap_or(input.len());
    let column = input[line_start..cursor].chars().count();

    let target = match code {
        KeyCode::Up => {
            if line_start == 0 {
                return false;
            }
            let previous_line_end = line_start - 1;
            let previous_line_start = input[..previous_line_end]
                .rfind('\n')
                .map(|idx| idx + 1)
                .unwrap_or(0);
            byte_offset_for_line_column(input, previous_line_start, previous_line_end, column)
        }
        KeyCode::Down => {
            if line_end >= input.len() {
                return false;
            }
            let next_line_start = line_end + 1;
            let next_line_end = input[next_line_start..]
                .find('\n')
                .map(|idx| next_line_start + idx)
                .unwrap_or(input.len());
            byte_offset_for_line_column(input, next_line_start, next_line_end, column)
        }
        _ => return false,
    };

    app.cursor_pos = target;
    true
}

/// Visual (wrapped-row) cursor movement using the composer's current render
/// width. Returns `None` when the width is unknown or the cursor is already on
/// the first/last visual row.
fn visual_line_move_in_composer(app: &App, code: KeyCode) -> Option<usize> {
    use crate::tui::ui::input_ui;

    let width = composer_area_width()?;
    let state: &dyn crate::tui::TuiState = app;
    let next_prompt = input_ui::next_input_prompt_number(state);
    let line_width = input_ui::composer_line_width(state, width, next_prompt)?;
    let delta = match code {
        KeyCode::Up => -1,
        KeyCode::Down => 1,
        _ => return None,
    };
    input_ui::visual_line_move(&app.input, app.cursor_pos, line_width, delta)
}

fn composer_area_width() -> Option<u16> {
    if let Some(area) = crate::tui::ui::last_layout_snapshot().and_then(|l| l.input_area)
        && area.width > 0
    {
        return Some(area.width);
    }
    crossterm::terminal::size()
        .ok()
        .map(|(w, _)| w)
        .filter(|w| *w > 0)
}

/// True when `modifiers` is exactly one of Ctrl, Alt(Option) or Cmd(Super),
/// the set of single modifiers we treat as "recall queued prompts / browse
/// history" when combined with Up/Down. Shift or any combination is excluded so
/// it doesn't shadow selection-extension or other chords.
pub(in crate::tui::app) fn is_prompt_recall_modifier(modifiers: KeyModifiers) -> bool {
    matches!(
        modifiers,
        KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER
    )
}

pub(in crate::tui::app) fn is_alternate_enter(code: KeyCode, modifiers: KeyModifiers) -> bool {
    code == KeyCode::Enter
        && modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::SUPER | KeyModifiers::META)
}

pub(in crate::tui::app) fn handle_prompt_history_navigation(
    app: &mut App,
    code: KeyCode,
    modifiers: KeyModifiers,
) -> bool {
    let explicit_history = modifiers == KeyModifiers::CONTROL;
    if !(modifiers.is_empty() || explicit_history) || !matches!(code, KeyCode::Up | KeyCode::Down) {
        return false;
    }

    let history = visible_prompt_history(app);
    if history.is_empty() {
        return false;
    }

    let target = if app.input.is_empty() {
        match code {
            KeyCode::Up => Some(history.len() - 1),
            KeyCode::Down => None,
            _ => None,
        }
    } else {
        let Some(current_index) = history.iter().rposition(|prompt| prompt == &app.input) else {
            if explicit_history && matches!(code, KeyCode::Up) {
                return history
                    .last()
                    .map(|prompt| {
                        app.remember_input_undo_state();
                        app.history_draft = Some(app.take_input_draft());
                        app.input = prompt.clone();
                        app.cursor_pos = app.input.len();
                        app.reset_tab_completion();
                        app.sync_model_picker_preview_from_input();
                    })
                    .is_some();
            }
            return false;
        };
        match code {
            KeyCode::Up => Some(current_index.saturating_sub(1)),
            KeyCode::Down if current_index + 1 < history.len() => Some(current_index + 1),
            KeyCode::Down => {
                if let Some(draft) = app.history_draft.take() {
                    app.restore_input_draft(draft);
                } else {
                    app.input.clear();
                    app.cursor_pos = 0;
                }
                app.reset_tab_completion();
                app.sync_model_picker_preview_from_input();
                return true;
            }
            _ => None,
        }
    };

    let Some(target) = target else {
        return false;
    };
    let Some(prompt) = history.get(target) else {
        return false;
    };
    app.input = prompt.clone();
    app.cursor_pos = app.input.len();
    app.reset_tab_completion();
    app.sync_model_picker_preview_from_input();
    true
}

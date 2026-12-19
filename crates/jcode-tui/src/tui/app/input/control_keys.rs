// Purpose: Apply control, command and alternate key editing operations.
// Invariants: Check selection and cursor boundaries before deletion and preserve empty-input actions.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/input/control_keys.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/completion_autocomplete.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/copy_selection.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/preview.rs
// ├── crates/jcode-tui/src/tui/app/input/clipboard.rs
// ├── crates/jcode-tui/src/tui/app/input/editing.rs
// ├── crates/jcode-tui/src/tui/app/input/queue.rs
// ├── crates/jcode-tui/src/tui/app/input/word_boundaries.rs
// ├── crates/jcode-tui/src/tui/app/input_images.rs
// ├── crates/jcode-tui/src/tui/app/input_images/draft.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_sim.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_undo.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_clear.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_paging.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/core.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// └── external: crossterm [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/input/control_keys.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/input/modal.rs
// ├── crates/jcode-tui/src/tui/app/input/shortcuts.rs
// └── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_01.rs
use super::*;

pub(in crate::tui::app) fn handle_control_key(app: &mut App, code: KeyCode) -> bool {
    match code {
        KeyCode::Char('u') => {
            delete_input_to_start(app);
            true
        }
        KeyCode::Char('k') => {
            delete_input_to_end(app);
            true
        }
        KeyCode::Char('z') => {
            app.undo_input_change();
            true
        }
        KeyCode::Char('x') => {
            cut_input_line_to_clipboard(app);
            true
        }
        KeyCode::Char('a') => {
            app.cursor_pos = 0;
            true
        }
        KeyCode::Char('e') => {
            app.cursor_pos = app.input.len();
            true
        }
        KeyCode::Char('b') => {
            if app.cursor_pos > 0 {
                app.cursor_pos = app.find_word_boundary_back();
            }
            true
        }
        KeyCode::Char('f') => {
            if app.cursor_pos < app.input.len() {
                app.cursor_pos = app.find_word_boundary_forward();
            }
            true
        }
        KeyCode::Char('w') | KeyCode::Char('\u{8}') | KeyCode::Backspace => {
            delete_input_word_back(app);
            true
        }
        KeyCode::Char('s') => {
            app.toggle_input_stash();
            true
        }
        KeyCode::Char('v') => {
            paste_from_clipboard(app);
            true
        }
        KeyCode::Tab | KeyCode::Char('t') => {
            app.queue_mode = !app.queue_mode;
            let mode_str = if app.queue_mode {
                "Queue mode: messages wait until response completes"
            } else {
                "Immediate mode: messages send next (no interrupt)"
            };
            app.set_status_notice(mode_str);
            true
        }
        KeyCode::Left => {
            if app.cursor_pos > 0 {
                app.cursor_pos = app.find_word_boundary_back();
            }
            true
        }
        KeyCode::Right => {
            if app.cursor_pos < app.input.len() {
                app.cursor_pos = app.find_word_boundary_forward();
            }
            true
        }
        KeyCode::Up => {
            retrieve_pending_message_for_edit(app);
            true
        }
        _ => false,
    }
}

pub(in crate::tui::app) fn delete_input_to_start(app: &mut App) {
    if app.cursor_pos > 0 {
        app.remember_input_undo_state();
    }
    app.remove_input_range(0, app.cursor_pos);
    app.sync_model_picker_preview_from_input();
}

pub(in crate::tui::app) fn delete_input_to_end(app: &mut App) {
    if app.cursor_pos < app.input.len() {
        app.remember_input_undo_state();
    }
    app.remove_input_range(app.cursor_pos, app.input.len());
    app.sync_model_picker_preview_from_input();
}

pub(in crate::tui::app) fn handle_super_key(app: &mut App, code: KeyCode) -> bool {
    match code {
        // Cmd+5 toggles the onboarding rehearsal (the real first-run flow, run
        // as if jcode were new on this machine).
        KeyCode::Char('5') => {
            app.toggle_onboarding_simulator();
            true
        }
        // macOS terminals that forward Command may report Command+Delete as Super+Backspace,
        // Super+Delete, or Super+DEL. Treat all of them as delete-the-previous-word, matching
        // the requested Cmd+Backspace = delete-by-word behavior.
        KeyCode::Backspace | KeyCode::Delete | KeyCode::Char('\u{7f}') => {
            delete_input_word_back(app);
            true
        }
        KeyCode::Left | KeyCode::Home | KeyCode::Char('a') => {
            app.cursor_pos = 0;
            true
        }
        KeyCode::Right | KeyCode::End | KeyCode::Char('e') => {
            app.cursor_pos = app.input.len();
            true
        }
        KeyCode::Char('z') => {
            app.undo_input_change();
            true
        }
        KeyCode::Char('x') => {
            cut_input_line_to_clipboard(app);
            true
        }
        KeyCode::Char('v') => {
            paste_from_clipboard(app);
            true
        }
        // Cmd+L mirrors Ctrl+L: terminal-style clear (blank spacer pushes
        // the transcript up into scrollback; terminals that forward Command
        // report it as Super+L).
        KeyCode::Char('l') => {
            app.clear_view_terminal_style();
            true
        }
        _ => false,
    }
}

/// Readline semantics for Ctrl+D: delete the character under the cursor when
/// there is text to delete, and only fall through to interrupt/quit on an
/// empty input line (issue #699). Every other terminal tool binds Ctrl+D to
/// forward-delete, so quitting mid-edit loses work and surprises users.
///
/// Returns true when the key was consumed as a forward delete.
pub(in crate::tui::app) fn try_ctrl_d_forward_delete(app: &mut App) -> bool {
    if app.is_processing || app.input.is_empty() {
        return false;
    }
    if app.cursor_pos >= app.input.len() {
        // Cursor at end of a non-empty line: nothing to delete forward, but
        // quitting here would still be a surprise while text is pending.
        return true;
    }
    let next = crate::tui::core::next_char_boundary(&app.input, app.cursor_pos);
    app.remember_input_undo_state();
    app.remove_input_range(app.cursor_pos, next);
    app.reset_tab_completion();
    app.sync_model_picker_preview_from_input();
    true
}

pub(in crate::tui::app) fn delete_input_word_back(app: &mut App) {
    let start = app.find_word_boundary_back();
    if start < app.cursor_pos {
        app.remember_input_undo_state();
    }
    app.remove_input_range(start, app.cursor_pos);
    app.sync_model_picker_preview_from_input();
}

pub(in crate::tui::app) fn handle_ctrl_alt_word_navigation(
    app: &mut App,
    code: KeyCode,
    modifiers: KeyModifiers,
) -> bool {
    if modifiers != (KeyModifiers::CONTROL | KeyModifiers::ALT) {
        return false;
    }
    match code {
        KeyCode::Char('h') => {
            app.cursor_pos = app.find_word_boundary_back();
            true
        }
        KeyCode::Char('l') => {
            app.cursor_pos = app.find_word_boundary_forward();
            true
        }
        _ => false,
    }
}

pub(in crate::tui::app) fn handle_alt_key(app: &mut App, code: KeyCode) -> bool {
    match code {
        // Alt/Option+Left/Right move by word, matching Alt+B / Alt+F.
        KeyCode::Left | KeyCode::Char('b') => {
            app.cursor_pos = app.find_word_boundary_back();
            true
        }
        KeyCode::Right | KeyCode::Char('f') => {
            app.cursor_pos = app.find_word_boundary_forward();
            true
        }
        KeyCode::Char('d') => {
            let end = app.find_word_boundary_forward();
            if app.cursor_pos < end {
                app.remember_input_undo_state();
            }
            app.remove_input_range(app.cursor_pos, end);
            app.sync_model_picker_preview_from_input();
            true
        }
        // macOS terminals vary between Backspace, Delete, and DEL for Option+Delete.
        // Keep all aliases on word-delete-back so the documented Alt/Option+Backspace works.
        KeyCode::Backspace | KeyCode::Delete | KeyCode::Char('\u{7f}') => {
            delete_input_word_back(app);
            true
        }
        KeyCode::Char('v') => {
            paste_from_clipboard(app);
            true
        }
        KeyCode::Char('a') if app.input.is_empty() => {
            app.copy_chat_viewport_context_to_clipboard();
            true
        }
        KeyCode::Char('e') => {
            let expanded = crate::tui::ui::viewport::toggle_prompt_history_expanded();
            app.prompt_history_backfill = (None, 0);
            app.maybe_backfill_expanded_prompt_history();
            app.set_status_notice(if expanded {
                "Prompt history: showing more previous prompts (Alt+E to collapse)"
            } else {
                "Prompt history: collapsed"
            });
            true
        }
        _ => false,
    }
}

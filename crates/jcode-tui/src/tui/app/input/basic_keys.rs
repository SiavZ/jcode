// Purpose: Handle Enter, ordinary editing keys and escape behavior.
// Invariants: Apply routing and preview decisions before submitting or clearing a draft.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/input/basic_keys.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/commands/poke.rs
// ├── crates/jcode-tui/src/tui/app/commands_overnight.rs
// ├── crates/jcode-tui/src/tui/app/completion_autocomplete.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/preview.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/session_load.rs
// ├── crates/jcode-tui/src/tui/app/input/drops.rs
// ├── crates/jcode-tui/src/tui/app/input/editing.rs
// ├── crates/jcode-tui/src/tui/app/input/followups.rs
// ├── crates/jcode-tui/src/tui/app/input/queue.rs
// ├── crates/jcode-tui/src/tui/app/input/session_routing.rs
// ├── crates/jcode-tui/src/tui/app/input/submission.rs
// ├── crates/jcode-tui/src/tui/app/input_images.rs
// ├── crates/jcode-tui/src/tui/app/input_images/draft.rs
// ├── crates/jcode-tui/src/tui/app/navigation/chat.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_undo.rs
// ├── crates/jcode-tui/src/tui/core.rs
// └── external: crossterm [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/input/basic_keys.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud_tests/queue.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/input_key_dispatch.rs
// └── crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/part_01.rs
use super::*;

pub(in crate::tui::app) fn handle_enter(app: &mut App) -> bool {
    if app.pending_login.is_some() {
        app.submit_input();
        return true;
    }
    promote_dropped_images(app);
    if app.activate_picker_from_preview() {
        return true;
    }
    if !app.input.is_empty() {
        if route_prompt_to_new_session_local(app) {
            return true;
        }
        match send_action(app, false) {
            SendAction::Submit => app.submit_input(),
            SendAction::Queue => queue_message(app),
            SendAction::Interleave => {
                let prepared = take_prepared_input(app);
                stage_local_interleave(app, prepared.expanded, prepared.images);
            }
        }
    }
    true
}

pub(in crate::tui::app) fn handle_basic_key(app: &mut App, code: KeyCode) -> bool {
    match code {
        KeyCode::Char(c) => handle_text_input(app, &c.to_string()),
        KeyCode::Backspace => {
            if app.cursor_pos > 0 {
                let prev = crate::tui::core::prev_char_boundary(&app.input, app.cursor_pos);
                app.remember_input_undo_state();
                app.remove_input_range(prev, app.cursor_pos);
                app.reset_tab_completion();
                app.sync_model_picker_preview_from_input();
            }
            true
        }
        KeyCode::Delete => {
            if app.cursor_pos < app.input.len() {
                let next = crate::tui::core::next_char_boundary(&app.input, app.cursor_pos);
                app.remember_input_undo_state();
                app.remove_input_range(app.cursor_pos, next);
                app.reset_tab_completion();
                app.sync_model_picker_preview_from_input();
            }
            true
        }
        KeyCode::Left => {
            if app.cursor_pos > 0 {
                app.cursor_pos = crate::tui::core::prev_char_boundary(&app.input, app.cursor_pos);
            } else {
                // Opt-in: Left on an empty input opens the active sessions
                // manager (no-op unless display.active_sessions_manager).
                app.maybe_open_active_sessions_on_left();
            }
            true
        }
        KeyCode::Right => {
            if app.cursor_pos < app.input.len() {
                app.cursor_pos = crate::tui::core::next_char_boundary(&app.input, app.cursor_pos);
            }
            true
        }
        KeyCode::Home => {
            app.cursor_pos = 0;
            true
        }
        KeyCode::End => {
            app.cursor_pos = app.input.len();
            true
        }
        KeyCode::Tab => {
            app.autocomplete();
            true
        }
        KeyCode::Up | KeyCode::PageUp => {
            let inc = if code == KeyCode::PageUp { 10 } else { 1 };
            app.scroll_up(inc);
            true
        }
        KeyCode::Down | KeyCode::PageDown => {
            let dec = if code == KeyCode::PageDown { 10 } else { 1 };
            app.scroll_down(dec);
            true
        }
        KeyCode::Esc => {
            if app
                .inline_interactive_state
                .as_ref()
                .map(|p| p.preview)
                .unwrap_or(false)
            {
                app.inline_interactive_state = None;
                app.inline_view_state = None;
                clear_input_for_escape(app);
            } else if app.inline_view_state.is_some() {
                app.inline_view_state = None;
                clear_input_for_escape(app);
            } else if !app.input.is_empty() {
                clear_input_for_escape(app);
            } else if app.is_processing && app.has_pending_user_followup() {
                // The user typed a new prompt while this turn ran, then hit
                // Esc: stop this turn and run the new prompt next. Keep it in
                // the queue (the interleave slot is cleared by the cancel
                // path) and leave auto-poke alone, since this is a redirect,
                // not "stop everything".
                app.cancel_requested = true;
                let mut followups = std::mem::take(&mut app.pending_soft_interrupts);
                app.pending_soft_interrupt_requests.clear();
                if let Some(interleave) = app.interleave_message.take()
                    && !interleave.trim().is_empty()
                {
                    followups.push(interleave);
                    // Keep attachments with this queued turn, not a later draft.
                    app.queued_message_images.append(&mut app.interleave_images);
                }
                app.interleave_images.clear();
                followups.append(&mut app.queued_messages);
                app.queued_messages = followups;
                app.set_status_notice("Interrupting... sending your next prompt");
            } else if app.is_processing {
                let disabled_auto_poke = app.auto_poke_incomplete_todos
                    || app
                        .queued_messages
                        .iter()
                        .any(|message| super::super::commands::is_poke_message(message));
                app.cancel_requested = true;
                app.interleave_message = None;
                app.interleave_images.clear();
                app.pending_soft_interrupts.clear();
                app.pending_soft_interrupt_requests.clear();
                let cancelled_overnight = app.cancel_overnight_for_interrupt();
                if disabled_auto_poke {
                    super::super::commands::disable_auto_poke(app);
                    if cancelled_overnight {
                        app.set_status_notice("Interrupting... Auto-poke OFF, overnight cancelled");
                    } else {
                        app.set_status_notice("Interrupting... Auto-poke OFF");
                    }
                } else if cancelled_overnight {
                    app.set_status_notice("Interrupting... Overnight cancelled");
                } else {
                    app.set_status_notice("Interrupting...");
                }
            } else {
                app.follow_chat_bottom();
                clear_input_for_escape(app);
            }
            true
        }
        _ => false,
    }
}

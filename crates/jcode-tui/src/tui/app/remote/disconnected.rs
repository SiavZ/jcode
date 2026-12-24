// Purpose: Keep terminal editing and queued submissions available while reconnecting.
// Invariants: Preserve selection and Unicode cursor boundaries. Wake SSH reconnect only after queueing a submission.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/disconnected.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── crates/jcode-tui-core/src/lib.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/login_keys.rs
// ├── crates/jcode-tui/src/tui/app/commands_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/completion_autocomplete.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/dialog_actions.rs
// ├── crates/jcode-tui/src/tui/app/helpers.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/preview.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/session_load.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/input/newline.rs
// ├── crates/jcode-tui/src/tui/app/input/redraw.rs
// ├── crates/jcode-tui/src/tui/app/input/session_routing.rs
// ├── crates/jcode-tui/src/tui/app/input_images.rs
// ├── crates/jcode-tui/src/tui/app/input_images/draft.rs
// ├── crates/jcode-tui/src/tui/app/input_selection.rs
// ├── crates/jcode-tui/src/tui/app/navigation/chat.rs
// ├── crates/jcode-tui/src/tui/app/navigation/panels.rs
// ├── crates/jcode-tui/src/tui/app/remote.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/update.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_undo.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_clear.rs
// ├── crates/jcode-tui/src/tui/app/terminal_liveness.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/app/voice_input.rs
// ├── crates/jcode-tui/src/tui/core.rs
// ├── crates/jcode-tui/src/tui/keybind.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── external: crossterm [runtime]
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/remote/disconnected.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/tests.rs
// ├── crates/jcode-tui/src/tui/app/commands_dispatch/tests.rs
// ├── crates/jcode-tui/src/tui/app/remote.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect/connect.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect/recovery.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests/korean_input.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_text_selection/remote_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/serverless_local_resume/rejections.rs
// └── crates/jcode-tui/src/tui/app/tests_input_scroll.rs
use super::*;

pub(super) fn handle_terminal_event_while_disconnected<B: Backend>(
    app: &mut App,
    terminal: &mut Terminal<B>,
    event: Option<std::result::Result<Event, std::io::Error>>,
) -> Result<bool>
where
    B::Error: Send + Sync + 'static,
{
    let mut needs_redraw = false;

    match event {
        Some(Ok(Event::FocusGained)) => {
            crate::tui::reapply_configured_terminal_modes_after_focus();
            needs_redraw |= app.set_client_focused(true);
            app.note_client_focus(true);
        }
        Some(Ok(Event::FocusLost)) => {
            app.set_client_focused(false);
        }
        Some(Ok(Event::Key(key))) => {
            let key = jcode_tui_core::korean_input::normalize_key_event(key);
            app.note_client_interaction();
            app.update_copy_badge_key_event(key);
            app.observe_voice_key_release(&key);
            if !app.handle_voice_key_event(&key)
                && matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat)
            {
                handle_disconnected_key_event(app, key)?;
            }
            needs_redraw = true;
        }
        Some(Ok(Event::Paste(text))) => {
            app.note_client_interaction();
            app.handle_paste(text);
            needs_redraw = true;
        }
        Some(Ok(Event::Mouse(mouse))) => {
            if !matches!(mouse.kind, MouseEventKind::Moved) {
                app.note_client_interaction();
                app.handle_mouse_event(mouse);
                needs_redraw = true;
            }
        }
        Some(Ok(Event::Resize(_, _))) => {
            needs_redraw = app.should_redraw_after_resize();
        }
        None => {
            // Exit orphaned clients when input closes and the terminal is gone.
            if crate::tui::app::terminal_liveness::terminal_abandoned() {
                crate::logging::warn(
                    "Terminal input closed and controlling terminal is gone while disconnected; exiting orphaned client",
                );
                app.should_quit = true;
            }
        }
        _ => {}
    }

    if needs_redraw {
        app.draw_connecting(terminal)?;
    }

    Ok(app.should_quit)
}

fn handle_disconnected_local_command(app: &mut App, trimmed: &str) -> bool {
    let handled = crate::tui::app::commands_dispatch::dispatch_local_command(app, trimmed);

    if handled {
        if trimmed.starts_with('/') {
            crate::telemetry::record_command_family(trimmed);
        }
        app.input.clear();
        app.cursor_pos = 0;
        app.reset_tab_completion();
        app.sync_model_picker_preview_from_input();
        app.clear_input_undo_history();
    }

    handled
}

fn queue_message_for_reconnect(app: &mut App) {
    if app.intercept_login_or_chat_key() {
        return;
    }
    input::promote_dropped_images(app);
    let trimmed = app.input.trim().to_string();
    if trimmed.is_empty() {
        return;
    }

    if trimmed.starts_with('/') {
        if handle_disconnected_local_command(app, &trimmed) {
            return;
        }
        app.set_status_notice("This command requires a live connection");
        return;
    }

    let prepared = input::take_prepared_input(app);
    input::stage_queued_input(app, prepared);
    if crate::tui::is_ssh_remote() {
        crate::tui::request_immediate_ssh_reconnect();
    }

    let queued_count = app.queued_messages.len();
    app.set_status_notice(format!(
        "Queued for send after reconnect ({} message{})",
        queued_count,
        if queued_count == 1 { "" } else { "s" }
    ));
}

#[cfg(test)]
pub(in crate::tui::app) fn handle_disconnected_key(
    app: &mut App,
    code: KeyCode,
    modifiers: KeyModifiers,
) -> Result<()> {
    handle_disconnected_key_internal(app, code, modifiers, None)
}

pub(in crate::tui::app) fn handle_disconnected_key_event(
    app: &mut App,
    event: KeyEvent,
) -> Result<()> {
    handle_disconnected_key_internal(
        app,
        event.code,
        event.modifiers,
        input::text_input_for_key_event(&event),
    )
}

fn handle_disconnected_key_internal(
    app: &mut App,
    code: KeyCode,
    modifiers: KeyModifiers,
    text_input: Option<String>,
) -> Result<()> {
    let mut code = code;
    let mut modifiers = modifiers;
    ctrl_bracket_fallback_to_esc(&mut code, &mut modifiers);

    if app.handle_ssh_login_key(code, modifiers, text_input.as_deref()) {
        return Ok(());
    }

    if app.dialog.is_some() {
        app.handle_dialog_key_offline(code, modifiers);
        return Ok(());
    }

    if input::handle_scroll_overlay_key(app, code)? {
        return Ok(());
    }

    // The relay may disappear after it delivered a terminal error. F2
    // needs only the saved session, not a working connection to that relay.
    if app.handle_local_resume_key(code, modifiers) {
        return Ok(());
    }

    if input::handle_account_shortcut(app, code, modifiers) {
        return Ok(());
    }
    if crate::tui::app::input_selection::handle_input_selection_key(app, code, modifiers) {
        return Ok(());
    }

    if handle_ctrl_kill_to_end(app, code, modifiers) {
        return Ok(());
    }

    if input::handle_navigation_shortcuts(app, code, modifiers) {
        return Ok(());
    }

    if input::handle_ctrl_alt_word_navigation(app, code, modifiers) {
        return Ok(());
    }

    if modifiers.contains(KeyModifiers::CONTROL) {
        match code {
            KeyCode::Char('d') if input::try_ctrl_d_forward_delete(app) => {
                return Ok(());
            }
            KeyCode::Char('c') | KeyCode::Char('d') => {
                input::clear_draft_or_request_quit(app);
                return Ok(());
            }
            KeyCode::Char('l') if !app.diff_pane_visible() => {
                app.clear_view_terminal_style();
                return Ok(());
            }
            _ => {
                if input::handle_control_key(app, code) {
                    return Ok(());
                }
            }
        }
    }

    let macos_option_shortcut =
        crate::tui::keybind::shortcut_char_for_macos_option_key(code, modifiers);
    if modifiers.contains(KeyModifiers::ALT) && input::handle_alt_key(app, code) {
        return Ok(());
    }
    if let Some(shortcut) = macos_option_shortcut
        && input::handle_alt_key(app, KeyCode::Char(shortcut))
    {
        return Ok(());
    }

    if modifiers.contains(KeyModifiers::SUPER) {
        match code {
            KeyCode::Backspace | KeyCode::Delete | KeyCode::Char('\u{7f}') => {
                input::delete_input_to_start(app);
                return Ok(());
            }
            KeyCode::Left | KeyCode::Home | KeyCode::Char('a') => {
                app.cursor_pos = 0;
                return Ok(());
            }
            KeyCode::Right | KeyCode::End | KeyCode::Char('e') => {
                app.cursor_pos = app.input.len();
                return Ok(());
            }
            KeyCode::Char('z') => {
                app.undo_input_change();
                return Ok(());
            }
            KeyCode::Char('x') => {
                input::cut_input_line_to_clipboard(app);
                return Ok(());
            }
            KeyCode::Char('v') => {
                app.paste_from_clipboard();
                return Ok(());
            }
            // Cmd+L mirrors Ctrl+L: terminal-style clear (blank spacer
            // pushes the transcript up into scrollback).
            KeyCode::Char('l') => {
                app.clear_view_terminal_style();
                return Ok(());
            }
            _ => {}
        }
    }

    if input::is_alternate_enter(code, modifiers) {
        queue_message_for_reconnect(app);
        return Ok(());
    }

    if app.new_terminal_key_matches(code, modifiers) {
        app.handle_new_terminal_hotkey();
        return Ok(());
    }

    if app.open_resume_key_matches(code, modifiers) {
        app.open_session_picker();
        return Ok(());
    }

    if crate::tui::app::input::newline::enter_inserts_newline(app, code, modifiers) {
        return Ok(());
    }

    if let Some(text) = text_input.or_else(|| input::text_input_for_key(code, modifiers)) {
        input::handle_text_input(app, &text);
        return Ok(());
    }

    // Never fall through and insert literal text for unhandled Ctrl+key chords. This stays after
    // text_input so Ctrl+Alt/AltGr symbols delivered as final printable text still work.
    if modifiers.contains(KeyModifiers::CONTROL) {
        return Ok(());
    }

    match code {
        KeyCode::Char(c) => handle_remote_char_input(app, c),
        KeyCode::Backspace => {
            if app.cursor_pos > 0 {
                let prev = crate::tui::core::prev_char_boundary(&app.input, app.cursor_pos);
                app.remember_input_undo_state();
                app.remove_input_range(prev, app.cursor_pos);
                app.reset_tab_completion();
                app.sync_model_picker_preview_from_input();
            }
        }
        KeyCode::Delete => {
            if app.cursor_pos < app.input.len() {
                let next = crate::tui::core::next_char_boundary(&app.input, app.cursor_pos);
                app.remember_input_undo_state();
                app.remove_input_range(app.cursor_pos, next);
                app.reset_tab_completion();
                app.sync_model_picker_preview_from_input();
            }
        }
        KeyCode::Left => {
            if app.cursor_pos > 0 {
                app.cursor_pos = crate::tui::core::prev_char_boundary(&app.input, app.cursor_pos);
            }
        }
        KeyCode::Right => {
            if app.cursor_pos < app.input.len() {
                app.cursor_pos = crate::tui::core::next_char_boundary(&app.input, app.cursor_pos);
            }
        }
        KeyCode::Home => app.cursor_pos = 0,
        KeyCode::End => app.cursor_pos = app.input.len(),
        KeyCode::Tab => {
            app.autocomplete();
        }
        KeyCode::Enter => {
            queue_message_for_reconnect(app);
        }
        KeyCode::Up | KeyCode::PageUp => {
            let inc = if code == KeyCode::PageUp { 10 } else { 1 };
            app.scroll_up(inc);
        }
        KeyCode::Down | KeyCode::PageDown => {
            let dec = if code == KeyCode::PageDown { 10 } else { 1 };
            app.scroll_down(dec);
        }
        KeyCode::Esc => {
            app.follow_chat_bottom();
            input::clear_input_for_escape(app);
        }
        _ => {}
    }

    Ok(())
}

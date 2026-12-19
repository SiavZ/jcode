// Purpose: Map pane, tier, navigation and control chords to local actions or daemon requests.
// Invariants: Keep modifier precedence and retain recalled drafts when interrupt cancellation fails.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/key_handling/key_events/shortcuts.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/commit_log.rs
// ├── crates/jcode-tui/src/tui/app/completion_navigation.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/keys.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/input/word_boundaries.rs
// ├── crates/jcode-tui/src/tui/app/input_images.rs
// ├── crates/jcode-tui/src/tui/app/input_images/draft.rs
// ├── crates/jcode-tui/src/tui/app/navigation/chat.rs
// ├── crates/jcode-tui/src/tui/app/navigation/diagram.rs
// ├── crates/jcode-tui/src/tui/app/navigation/panels.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history/search.rs
// ├── crates/jcode-tui/src/tui/app/remote.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/tiers.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/shortcut_hints.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_undo.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_clear.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_panels.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/todos_view.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/keybind.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── external: anyhow [runtime]
// └── external: crossterm [runtime]
use super::*;

pub(super) async fn handle(
    app: &mut App,
    code: KeyCode,
    modifiers: KeyModifiers,
    remote: &mut RemoteConnection,
) -> Result<bool> {
    let macos_option_shortcut =
        crate::tui::keybind::shortcut_char_for_macos_option_key(code, modifiers);
    if app.toggle_keys.diagram_pane.matches(code, modifiers) {
        app.toggle_diagram_pane_position();
        return Ok(true);
    }
    if let Some(direction) = app.model_switch_keys.direction_for(code, modifiers) {
        app.record_keybinding_fast(crate::tui::app::shortcut_hints::LearnableAction::ModelSwitch);
        remote.cycle_model(direction).await?;
        return Ok(true);
    }
    if let Some(direction) = app.effort_switch_keys.direction_for(code, modifiers) {
        app.record_keybinding_fast(crate::tui::app::shortcut_hints::LearnableAction::EffortCycle);
        apply_remote_effort_direction(app, remote, direction).await?;
        return Ok(true);
    }
    if let Some(direction) = app.speed_switch_keys.direction_for(code, modifiers) {
        apply_remote_speed_direction(app, remote, direction).await?;
        return Ok(true);
    }
    if cfg!(target_os = "macos")
        && !matches!(app.status, ProcessingStatus::RunningTool(_))
        && let Some(direction) = app
            .effort_switch_keys
            .macos_option_arrow_escape_direction_for(code, modifiers)
    {
        apply_remote_effort_direction(app, remote, direction).await?;
        return Ok(true);
    }
    if app.toggle_keys.typing_scroll_lock.matches(code, modifiers) {
        app.toggle_typing_scroll_lock();
        return Ok(true);
    }
    if app.toggle_keys.todo_card.matches(code, modifiers) {
        app.toggle_todo_card();
        if crate::tui::is_ssh_remote() {
            remote.request_todos().await?;
        }
        return Ok(true);
    }
    if app.centered_toggle_keys.matches(code, modifiers) {
        app.record_keybinding_fast(crate::tui::app::shortcut_hints::LearnableAction::Alignment);
        app.toggle_centered_mode();
        return Ok(true);
    }
    app.normalize_diagram_state();
    let diagram_available = app.diagram_available();
    if app.handle_diagram_focus_key(code, modifiers, diagram_available) {
        return Ok(true);
    }
    if app.handle_diff_pane_focus_key(code, modifiers) {
        return Ok(true);
    }

    if input::handle_ctrl_alt_word_navigation(app, code, modifiers) {
        return Ok(true);
    }

    if modifiers.contains(KeyModifiers::ALT) || macos_option_shortcut.is_some() {
        let alt_code = macos_option_shortcut.map(KeyCode::Char).unwrap_or(code);
        match alt_code {
            KeyCode::Char('b') => {
                // Cloud/reconnected clients can display a connection phase while
                // the server is still executing a tool. The server is authoritative.
                if app.is_processing || matches!(app.status, ProcessingStatus::RunningTool(_)) {
                    remote.background_tool().await?;
                    app.set_status_notice("Moving tool to background...");
                    return Ok(true);
                }
                app.cursor_pos = app.find_word_boundary_back();
                return Ok(true);
            }
            // Alt/Option+Left/Right move by word, matching Alt+B / Alt+F.
            KeyCode::Left => {
                app.cursor_pos = app.find_word_boundary_back();
                return Ok(true);
            }
            KeyCode::Char('f') | KeyCode::Right => {
                app.cursor_pos = app.find_word_boundary_forward();
                return Ok(true);
            }
            KeyCode::Char('d') => {
                let end = app.find_word_boundary_forward();
                if app.cursor_pos < end {
                    app.remember_input_undo_state();
                }
                app.remove_input_range(app.cursor_pos, end);
                return Ok(true);
            }
            KeyCode::Backspace | KeyCode::Delete | KeyCode::Char('\u{7f}') => {
                input::delete_input_word_back(app);
                return Ok(true);
            }
            KeyCode::Char('v') => {
                app.paste_from_clipboard();
                return Ok(true);
            }
            KeyCode::Char('e') => {
                input::handle_alt_key(app, KeyCode::Char('e'));
                return Ok(true);
            }
            _ => {}
        }
    }

    if modifiers.contains(KeyModifiers::SUPER) {
        match code {
            KeyCode::Backspace | KeyCode::Delete | KeyCode::Char('\u{7f}') => {
                input::delete_input_word_back(app);
                return Ok(true);
            }
            KeyCode::Left | KeyCode::Home | KeyCode::Char('a') => {
                app.cursor_pos = 0;
                return Ok(true);
            }
            KeyCode::Right | KeyCode::End | KeyCode::Char('e') => {
                app.cursor_pos = app.input.len();
                return Ok(true);
            }
            KeyCode::Char('z') => {
                app.undo_input_change();
                return Ok(true);
            }
            KeyCode::Char('x') => {
                input::cut_input_line_to_clipboard(app);
                return Ok(true);
            }
            KeyCode::Char('v') => {
                app.paste_from_clipboard();
                return Ok(true);
            }
            // Cmd+L mirrors Ctrl+L: terminal-style clear (blank spacer
            // pushes the transcript up into scrollback).
            KeyCode::Char('l') => {
                app.clear_view_terminal_style();
                return Ok(true);
            }
            _ => {}
        }
    }

    if app.handle_command_suggestion_key(code, modifiers) {
        return Ok(true);
    }

    if input::handle_account_shortcut(app, code, modifiers) {
        return Ok(true);
    }

    if handle_ctrl_kill_to_end(app, code, modifiers) {
        return Ok(true);
    }

    if let Some(amount) = app.scroll_keys.scroll_amount(code, modifiers) {
        if amount < 0 {
            app.scroll_up((-amount) as usize);
        } else {
            app.scroll_down(amount as usize);
        }
        return Ok(true);
    }

    if let Some(dir) = app.scroll_keys.prompt_jump(code, modifiers) {
        if dir < 0 {
            app.scroll_to_prev_prompt();
        } else {
            app.scroll_to_next_prompt();
        }
        return Ok(true);
    }

    if let Some(ratio) = App::ctrl_side_panel_ratio_preset(&code, modifiers) {
        app.set_side_panel_ratio_preset(ratio);
        return Ok(true);
    }

    if let Some(rank) = App::ctrl_prompt_rank(&code, modifiers) {
        app.scroll_to_recent_prompt_rank(rank);
        return Ok(true);
    }

    if app.centered_toggle_keys.matches(code, modifiers) {
        app.record_keybinding_fast(crate::tui::app::shortcut_hints::LearnableAction::Alignment);
        app.toggle_centered_mode();
        return Ok(true);
    }

    if app.scroll_keys.is_to_bottom(code, modifiers) {
        app.jump_to_chat_bottom();
        return Ok(true);
    }

    if app.scroll_keys.is_bookmark(code, modifiers) {
        app.toggle_scroll_bookmark();
        return Ok(true);
    }

    if code == KeyCode::BackTab {
        app.cycle_model_favorite_hotkey();
        return Ok(true);
    }

    if app.toggle_keys.commit_log.matches(code, modifiers) {
        app.toggle_commit_log_overlay();
        return Ok(true);
    }

    if app.toggle_keys.diff_mode_cycle.matches(code, modifiers) {
        app.diff_mode = app.diff_mode.cycle();
        if !app.diff_pane_visible() {
            app.diff_pane_focus = false;
        }
        let status = format!("Diffs: {}", app.diff_mode.label());
        app.set_status_notice(&status);
        return Ok(true);
    }

    if modifiers == KeyModifiers::CONTROL && code == KeyCode::Down {
        input::handle_prompt_history_navigation(app, code, modifiers);
        return Ok(true);
    }

    if modifiers.contains(KeyModifiers::CONTROL) {
        if app.handle_diagram_ctrl_key(code, diagram_available) {
            return Ok(true);
        }
        match code {
            KeyCode::Char('b') => {
                if app.is_processing || matches!(app.status, ProcessingStatus::RunningTool(_)) {
                    remote.background_tool().await?;
                    app.set_status_notice("Moving tool to background...");
                    return Ok(true);
                }
                if app.cursor_pos > 0 {
                    app.cursor_pos = app.find_word_boundary_back();
                }
                return Ok(true);
            }
            KeyCode::Char('d') if input::try_ctrl_d_forward_delete(app) => {
                return Ok(true);
            }
            KeyCode::Char('c') | KeyCode::Char('d') => {
                if app.is_processing {
                    remote.cancel_with_reason("keyboard_ctrl_c_or_d").await?;
                    app.set_status_notice("Interrupting...");
                } else {
                    input::clear_draft_or_request_quit(app);
                }
                return Ok(true);
            }
            KeyCode::Char('r') => {
                app.open_prompt_history_search();
                return Ok(true);
            }
            KeyCode::Char('l') => {
                // Terminal-style clear: a viewport-height blank spacer pushes
                // the transcript up into scrollback, leaving a clean prompt.
                // Nothing is deleted; /cls does the actual view wipe. The
                // diagram/diff focus handler above wins while a pane is
                // available.
                app.clear_view_terminal_style();
                return Ok(true);
            }
            KeyCode::Char('u') => {
                input::delete_input_to_start(app);
                return Ok(true);
            }
            KeyCode::Char('k') => {
                input::delete_input_to_end(app);
                return Ok(true);
            }
            KeyCode::Char('z') => {
                app.undo_input_change();
                return Ok(true);
            }
            KeyCode::Char('x') => {
                input::cut_input_line_to_clipboard(app);
                return Ok(true);
            }
            KeyCode::Char('a') => {
                app.cursor_pos = 0;
                return Ok(true);
            }
            KeyCode::Char('e') => {
                app.cursor_pos = app.input.len();
                return Ok(true);
            }
            KeyCode::Char('f') => {
                if app.cursor_pos < app.input.len() {
                    app.cursor_pos = app.find_word_boundary_forward();
                }
                return Ok(true);
            }
            KeyCode::Left => {
                if app.cursor_pos > 0 {
                    app.cursor_pos = app.find_word_boundary_back();
                }
                return Ok(true);
            }
            KeyCode::Right => {
                if app.cursor_pos < app.input.len() {
                    app.cursor_pos = app.find_word_boundary_forward();
                }
                return Ok(true);
            }
            KeyCode::Char('w') | KeyCode::Char('\u{8}') | KeyCode::Backspace => {
                input::delete_input_word_back(app);
                return Ok(true);
            }
            KeyCode::Char('s') => {
                app.toggle_input_stash();
                return Ok(true);
            }
            KeyCode::Char('v') => {
                app.paste_from_clipboard();
                return Ok(true);
            }
            KeyCode::Tab | KeyCode::Char('t') => {
                app.queue_mode = !app.queue_mode;
                let mode_str = if app.queue_mode {
                    "Queue mode: messages wait until response completes"
                } else {
                    "Immediate mode: messages send next (no interrupt)"
                };
                app.set_status_notice(mode_str);
                return Ok(true);
            }
            KeyCode::Up => {
                let had_server_interrupts = !app.pending_soft_interrupts.is_empty();
                let had_pending = app.retrieve_pending_message_for_edit();
                if had_pending && had_server_interrupts {
                    if let Err(error) = remote.cancel_soft_interrupts().await {
                        app.push_display_message(DisplayMessage::error(format!(
                            "Recalled draft retained, but server interrupt cancellation failed: {error}"
                        )));
                        app.set_status_notice("Draft recalled locally; server cancellation failed");
                    }
                } else if !had_pending {
                    input::handle_prompt_history_navigation(app, code, modifiers);
                }
                return Ok(true);
            }
            KeyCode::Down => {
                input::handle_prompt_history_navigation(app, code, modifiers);
                return Ok(true);
            }
            _ => {}
        }
    }

    Ok(false)
}

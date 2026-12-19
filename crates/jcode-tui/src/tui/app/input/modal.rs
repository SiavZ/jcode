// Purpose: Dispatch focused overlays, global controls and draft-clear or quit requests.
// Invariants: Let the active modal consume keys before ordinary composer handling.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/input/modal.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker/actions.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker_saved_accounts/tables.rs
// ├── crates/jcode-tui/src/tui/app/commands_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/commands_overnight.rs
// ├── crates/jcode-tui/src/tui/app/commit_log.rs
// ├── crates/jcode-tui/src/tui/app/completion_autocomplete.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/copy_selection.rs
// ├── crates/jcode-tui/src/tui/app/copy_selection/keys.rs
// ├── crates/jcode-tui/src/tui/app/dialog_actions.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/keys.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/preview.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/preview_keys.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/session_actions.rs
// ├── crates/jcode-tui/src/tui/app/input/control_keys.rs
// ├── crates/jcode-tui/src/tui/app/input/shortcuts.rs
// ├── crates/jcode-tui/src/tui/app/input_images.rs
// ├── crates/jcode-tui/src/tui/app/misc_ui/overlays.rs
// ├── crates/jcode-tui/src/tui/app/navigation/diagram.rs
// ├── crates/jcode-tui/src/tui/app/navigation/panels.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history/search.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_undo.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_clear.rs
// ├── external: anyhow [runtime]
// └── external: crossterm [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/input/modal.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/input_key_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_image_provenance.rs
// └── crates/jcode-tui/src/tui/app/tests/input_image_provenance/image_dispatch.rs
use super::*;

pub(in crate::tui::app) fn handle_modal_key(
    app: &mut App,
    code: KeyCode,
    modifiers: KeyModifiers,
) -> Result<bool> {
    if app.prompt_history_search.is_some() {
        app.handle_prompt_history_search_key(code, modifiers);
        return Ok(true);
    }

    if app.dialog.is_some() {
        app.handle_dialog_key_offline(code, modifiers);
        return Ok(true);
    }

    if handle_scroll_overlay_key(app, code)? {
        return Ok(true);
    }

    if app.session_picker_overlay.is_some() {
        app.handle_session_picker_key(code, modifiers)?;
        return Ok(true);
    }

    if app.login_picker_overlay.is_some() {
        if super::super::commands_dispatch::ssh_local_action_blocked(app, "Local login picker") {
            app.login_picker_overlay = None;
            return Ok(true);
        }
        app.handle_login_picker_key(code, modifiers)?;
        return Ok(true);
    }

    if app.account_picker_overlay.is_some() {
        if super::super::commands_dispatch::ssh_local_action_blocked(app, "Local account picker") {
            app.account_picker_overlay = None;
            return Ok(true);
        }
        if let Some(command) = app.next_account_picker_action(code, modifiers)? {
            app.handle_account_picker_command(command);
        }
        return Ok(true);
    }

    if app.copy_selection_mode {
        if modifiers.contains(KeyModifiers::CONTROL)
            && matches!(code, KeyCode::Char('c') | KeyCode::Char('d'))
        {
            // Ctrl+C over an active selection is universal copy muscle
            // memory. Falling through here used to reach the global handler,
            // which quits when idle, so trying to copy an error message
            // closed jcode and lost the error (issue #497). Only fall
            // through (interrupt/quit) when nothing is selected.
            if code == KeyCode::Char('c')
                && app
                    .current_copy_selection_text()
                    .is_some_and(|text| !text.is_empty())
            {
                app.copy_current_selection_to_clipboard();
                return Ok(true);
            }
            return Ok(false);
        }

        let _ = app.handle_copy_selection_key(code, modifiers)
            || handle_navigation_shortcuts(app, code, modifiers);
        return Ok(true);
    }

    if let Some(ref picker) = app.inline_interactive_state
        && !picker.preview
    {
        app.handle_inline_interactive_key(code, modifiers)?;
        return Ok(true);
    }

    app.handle_inline_interactive_preview_key(&code, modifiers)
}

pub(in crate::tui::app) fn handle_scroll_overlay_key(app: &mut App, code: KeyCode) -> Result<bool> {
    // This overlay seam is shared by local/replay and live remote clients.
    if app.panel_image_preview.is_some() {
        if matches!(code, KeyCode::Esc | KeyCode::Enter | KeyCode::Char('q')) {
            app.close_panel_image_preview();
        }
    } else if app.commit_log_overlay.is_some() {
        app.handle_commit_log_key(code)?;
    } else if app.changelog_scroll.is_some() {
        app.handle_changelog_key(code)?;
    } else if app.help_scroll.is_some() {
        app.handle_help_key(code)?;
    } else if app.model_status_scroll.is_some() {
        app.handle_model_status_key(code)?;
    } else {
        return Ok(false);
    }

    Ok(true)
}

/// Idle Ctrl+C/Ctrl+D: discard a pending draft (text and/or attached images)
/// first and arm quit, so the next press exits. With nothing drafted, fall
/// through to the normal quit confirmation. Shared by the local, remote and
/// disconnected key handlers so every mode behaves the same.
pub(in crate::tui::app) fn clear_draft_or_request_quit(app: &mut App) {
    if app.input.is_empty() && app.pending_images.is_empty() {
        app.handle_quit_request();
        return;
    }
    // Always push a snapshot (even for an image-only draft that matches the
    // previous entry) so the stashed images have their own undo step.
    app.ensure_input_image_markers();
    app.push_input_undo_snapshot((
        app.input.clone(),
        app.cursor_pos.min(app.input.len()),
        std::sync::Arc::new(app.pending_images.clone()),
        app.input_image_markers.clone(),
        std::sync::Arc::new(app.pasted_contents.clone()),
    ));
    if !app.pending_images.is_empty() {
        let depth = app.input_undo_stack.len();
        app.cleared_draft_images
            .push((depth, std::mem::take(&mut app.pending_images)));
    }
    app.input.clear();
    app.pasted_contents.clear();
    app.input_image_markers = Default::default();
    app.cursor_pos = 0;
    app.reset_tab_completion();
    app.sync_model_picker_preview_from_input();
    app.quit_pending = Some(Instant::now());
    app.set_status_notice("Input cleared. Press Ctrl+C again to quit");
}

pub(in crate::tui::app) fn handle_global_control_shortcuts(
    app: &mut App,
    code: KeyCode,
    diagram_available: bool,
) -> bool {
    if app.handle_diagram_ctrl_key(code, diagram_available) {
        return true;
    }

    match code {
        KeyCode::Char('d') if try_ctrl_d_forward_delete(app) => true,
        KeyCode::Char('c') | KeyCode::Char('d') => {
            if app.is_processing {
                app.cancel_requested = true;
                app.interleave_message = None;
                app.interleave_images.clear();
                app.pending_soft_interrupts.clear();
                app.pending_soft_interrupt_requests.clear();
                if app.cancel_overnight_for_interrupt() {
                    app.set_status_notice("Interrupting... Overnight cancelled");
                } else {
                    app.set_status_notice("Interrupting...");
                }
            } else {
                clear_draft_or_request_quit(app);
            }
            true
        }
        KeyCode::Char('r') => {
            app.open_prompt_history_search();
            true
        }
        KeyCode::Char('a') if app.input.is_empty() => {
            app.copy_chat_viewport_context_to_clipboard();
            true
        }
        // Ctrl+L: terminal-style clear - a viewport-height blank spacer
        // pushes the transcript up into scrollback, leaving a clean prompt.
        // Nothing is deleted; scroll up to see history, /cls actually wipes
        // the view. Only reachable when no side pane claimed 'l' for focus
        // (handle_diagram_ctrl_key runs first and wins while a diagram or
        // diff pane is available).
        KeyCode::Char('l') => {
            app.clear_view_terminal_style();
            true
        }
        _ => handle_control_key(app, code),
    }
}

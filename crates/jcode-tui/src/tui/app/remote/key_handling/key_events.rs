// Purpose: Normalize terminal key events and choose modal, shortcut, navigation or composer handling.
// Invariants: Consume terminal replies before shortcuts and retain the prior empty Escape only for the rewind chord.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/key_handling/key_events.rs
// ├── crates/jcode-tui/src/tui/app/commands.rs
// ├── crates/jcode-tui/src/tui/app/completion_autocomplete.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/copy_selection.rs
// ├── crates/jcode-tui/src/tui/app/dictation.rs
// ├── crates/jcode-tui/src/tui/app/helpers.rs
// ├── crates/jcode-tui/src/tui/app/hotkey_feedback.rs
// ├── crates/jcode-tui/src/tui/app/idle_hibernation.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/keys.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/preview.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/session_load.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/input/followups.rs
// ├── crates/jcode-tui/src/tui/app/input/newline.rs
// ├── crates/jcode-tui/src/tui/app/input/session_routing.rs
// ├── crates/jcode-tui/src/tui/app/input_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/input_images.rs
// ├── crates/jcode-tui/src/tui/app/input_key_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/model_context_offers.rs
// ├── crates/jcode-tui/src/tui/app/navigation/chat.rs
// ├── crates/jcode-tui/src/tui/app/navigation/diagram.rs
// ├── crates/jcode-tui/src/tui/app/panel_controls.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_switch.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch/split.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/enter.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events/overlays.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events/shortcuts.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/rewind.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/update.rs
// ├── crates/jcode-tui/src/tui/app/remote/workspace.rs
// ├── crates/jcode-tui/src/tui/app/rewind.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_undo.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_maintenance_merge.rs
// ├── crates/jcode-tui/src/tui/app/swarm_navigation/actions.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_panel.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/info_widget.rs
// ├── crates/jcode-tui/src/tui/keybind.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── external: anyhow [runtime]
// └── external: crossterm [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/remote/key_handling/key_events.rs
// ├── crates/jcode-tui/src/tui/app/remote/debug.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch/ssh_slash_tests.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling.rs
// ├── crates/jcode-tui/src/tui/app/remote/terminal.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests/client_reload_safety.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_failover_routes/fallback_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_failover_routes_additional_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01/panel_shortcuts.rs
// └── crates/jcode-tui/src/tui/app/tests/serverless_local_resume.rs
use super::*;

mod overlays;
mod shortcuts;
pub(in crate::tui::app) async fn handle_remote_key(
    app: &mut App,
    code: KeyCode,
    modifiers: KeyModifiers,
    remote: &mut RemoteConnection,
) -> Result<()> {
    handle_remote_key_internal(app, code, modifiers, remote, None).await
}

pub(in crate::tui::app) async fn handle_remote_key_event(
    app: &mut App,
    event: KeyEvent,
    remote: &mut RemoteConnection,
) -> Result<()> {
    if event.code == KeyCode::Esc && event.kind != crossterm::event::KeyEventKind::Press {
        return Ok(());
    }
    handle_remote_key_internal(
        app,
        event.code,
        event.modifiers,
        remote,
        input::text_input_for_key_event(&event),
    )
    .await
}

async fn handle_remote_key_internal(
    app: &mut App,
    code: KeyCode,
    modifiers: KeyModifiers,
    remote: &mut RemoteConnection,
    text_input: Option<String>,
) -> Result<()> {
    app.wake_idle_hibernation();
    if app.consume_terminal_reply_key(code, modifiers, text_input.as_deref()) {
        return Ok(());
    }
    let mut code = code;
    let mut modifiers = modifiers;
    ctrl_bracket_fallback_to_esc(&mut code, &mut modifiers);
    // Modal Esc and intervening keys cannot arm the composer rewind chord.
    let previous_empty_escape = app.rewind_ui.last_empty_escape.take();

    if overlays::handle(app, code, modifiers, remote, text_input.as_deref()).await? {
        return Ok(());
    }
    // Inline hotkey feedback: when a known-but-rarely-used chord is pressed,
    // show "you just pressed X → does Y". Placed after the overlay handlers so
    // overlay-local keys stay silent. Unknown chords are reported at the
    // fall-through points below.
    app.observe_known_hotkey(code, modifiers, true);

    if input::handle_visible_copy_shortcut(app, code, modifiers) {
        return Ok(());
    }

    if input::is_next_prompt_new_session_hotkey(code, modifiers) {
        app.toggle_next_prompt_new_session_routing();
        return Ok(());
    }

    if app.dictation_key_matches(code, modifiers) {
        // The microphone belongs to this terminal. Completed transcripts use
        // the same remote input path as typed prompts.
        app.handle_dictation_trigger();
        return Ok(());
    }

    if app.new_terminal_key_matches(code, modifiers) {
        if crate::tui::is_ssh_remote() {
            app.set_status_notice(
                "New local terminal disabled for SSH sessions; launch jcode --ssh separately",
            );
            return Ok(());
        }
        app.handle_new_terminal_hotkey();
        return Ok(());
    }

    if app.handle_local_resume_key(code, modifiers) {
        return Ok(());
    }

    // Accept an armed post-error fallback offer: stage the route switch and
    // resend so the remote dispatcher applies it (SetRoute + payload resend).
    // Checked before the merge offer to match the local key-handling order
    // (both share the same accept key).
    if app.pending_fallback_offer.is_some()
        && !app.is_processing
        && app.fallback_switch_key_matches(code, modifiers)
    {
        app.apply_pending_fallback_offer();
        return Ok(());
    }

    // Accept an armed "merge the diverged update" offer (self-dev/remote
    // sessions surface the same update card as local ones).
    if app.merge_offer_key_matches(code, modifiers) {
        if crate::tui::is_ssh_remote() {
            app.set_status_notice("Update the SSH server on its host");
            return Ok(());
        }
        app.accept_update_merge_offer();
        return Ok(());
    }

    if app.handle_swarm_return_shortcut(code, modifiers) {
        return Ok(());
    }
    if app.open_resume_key_matches(code, modifiers) {
        if app.wait_for_prompt_history_switch() {
            return Ok(());
        }
        if crate::tui::is_ssh_remote() {
            app.set_status_notice(
                "Local session picker disabled for SSH; use --ssh HOST --resume REMOTE_ID",
            );
            return Ok(());
        }
        app.open_session_picker();
        return Ok(());
    }

    if handle_workspace_navigation_key(app, code, modifiers, remote).await? {
        return Ok(());
    }

    if app.toggle_keys.auto_poke.matches(code, modifiers) {
        // The daemon owns the policy even when its socket is local. Mirror
        // state only on RuntimeCommandResult, not optimistically on keypress.
        let args = if app.auto_poke_incomplete_todos {
            vec!["off".to_string()]
        } else if app.is_processing {
            vec!["on".to_string()]
        } else {
            Vec::new()
        };
        remote.runtime_command("poke", args).await?;
        app.set_status_notice("Requested remote poke toggle");
        return Ok(());
    }

    if app.toggle_keys.copy_selection.matches(code, modifiers) {
        app.toggle_copy_selection_mode();
        return Ok(());
    }

    if app
        .toggle_keys
        .diagram_pane_visibility
        .matches(code, modifiers)
    {
        app.toggle_diagram_pane();
        return Ok(());
    }

    if app.toggle_keys.side_panel.matches(code, modifiers) {
        app.toggle_side_panel();
        return Ok(());
    }

    if app.toggle_keys.info_widget.matches(code, modifiers) {
        crate::tui::info_widget::toggle_enabled();
        let status = if crate::tui::info_widget::is_enabled() {
            "Info widget: ON"
        } else {
            "Info widget: OFF"
        };
        app.set_status_notice(status);
        return Ok(());
    }

    // Alt+N toggles the dedicated swarm page. Passive worker status lives in
    // pinned todos rather than a separate inline controls strip.
    if app.toggle_keys.swarm_panel_focus.matches(code, modifiers) {
        match app.cycle_swarm_panel_view() {
            app_mod::tui_state::SwarmPanelView::Chat => {
                app.set_status_notice("Swarm view closed");
            }
            app_mod::tui_state::SwarmPanelView::FullPage => {
                app.set_status_notice(crate::tui::keybind::swarm_page_hint());
            }
        }
        return Ok(());
    }
    {
        use crate::tui::TuiState as _;
        if app.handle_swarm_agent_shortcut(code, modifiers)
            || (app.swarm_panel_focused() && app.handle_swarm_panel_key(code, modifiers))
        {
            return Ok(());
        }
    }

    if shortcuts::handle(app, code, modifiers, remote).await? {
        return Ok(());
    }
    if input::is_alternate_enter(code, modifiers) && app.pending_account_input.is_some() {
        return submit_remote_enter_input(app, remote).await;
    }

    if input::is_alternate_enter(code, modifiers) && input::try_queue_command(app) {
        return Ok(());
    }

    if input::is_alternate_enter(code, modifiers) && !app.input.trim().starts_with('/') {
        if app.activate_picker_from_preview() {
            return Ok(());
        }

        if !app.input.is_empty() {
            let Some(prepared) = take_remote_draft(app, remote) else {
                return Ok(());
            };

            if app.route_next_prompt_to_new_session {
                route_prepared_input_to_new_remote_session(app, remote, prepared).await?;
                return Ok(());
            }

            match app.send_action(true) {
                SendAction::Submit => submit_prepared_remote_input(app, remote, prepared).await?,
                SendAction::Queue => {
                    queue_prepared_remote_input(app, prepared);
                }
                SendAction::Interleave => {
                    app.send_interleave_now(prepared.expanded, prepared.images, remote)
                        .await;
                }
            }
        }
        return Ok(());
    }

    if crate::tui::app::input::newline::enter_inserts_newline(app, code, modifiers) {
        return Ok(());
    }

    if input::handle_multiline_input_navigation(app, code, modifiers)
        || input::handle_prompt_history_navigation(app, code, modifiers)
    {
        return Ok(());
    }

    if let Some(text) = text_input.or_else(|| input::text_input_for_key(code, modifiers)) {
        input::handle_text_input(app, &text);
        return Ok(());
    }

    // Never fall through and insert literal text for unhandled Ctrl+key chords. This stays after
    // text_input so Ctrl+Alt/AltGr symbols delivered as final printable text still work.
    if modifiers.contains(KeyModifiers::CONTROL) {
        app.note_unrecognized_hotkey(code, modifiers, true);
        return Ok(());
    }

    if app
        .inline_interactive_state
        .as_ref()
        .map(|p| p.preview)
        .unwrap_or(false)
    {
        match code {
            KeyCode::Up | KeyCode::Down | KeyCode::PageUp | KeyCode::PageDown => {
                return app.handle_inline_interactive_key(code, modifiers);
            }
            _ => {}
        }
    }

    // A modified chord (or function key) that reached this point is not bound
    // to anything; tell the user instead of silently swallowing it.
    app.note_unrecognized_hotkey(code, modifiers, true);

    match code {
        KeyCode::Char(c) => {
            handle_remote_char_input(app, c);
        }
        KeyCode::Backspace => {
            if app.cursor_pos > 0 {
                let prev = core::prev_char_boundary(&app.input, app.cursor_pos);
                app.remember_input_undo_state();
                app.remove_input_range(prev, app.cursor_pos);
                app.reset_tab_completion();
                app.sync_model_picker_preview_from_input();
            }
        }
        KeyCode::Delete => {
            if app.cursor_pos < app.input.len() {
                let next = core::next_char_boundary(&app.input, app.cursor_pos);
                app.remember_input_undo_state();
                app.remove_input_range(app.cursor_pos, next);
                app.reset_tab_completion();
                app.sync_model_picker_preview_from_input();
            }
        }
        KeyCode::Left => {
            if app.cursor_pos > 0 {
                app.cursor_pos = core::prev_char_boundary(&app.input, app.cursor_pos);
            } else {
                // Opt-in: Left on an empty input opens the active sessions
                // manager (no-op unless display.active_sessions_manager).
                app.maybe_open_active_sessions_on_left();
            }
        }
        KeyCode::Right => {
            if app.cursor_pos < app.input.len() {
                app.cursor_pos = core::next_char_boundary(&app.input, app.cursor_pos);
            }
        }
        KeyCode::Home => {
            app.cursor_pos = 0;
        }
        KeyCode::End => {
            app.cursor_pos = app.input.len();
        }
        KeyCode::Tab => {
            app.autocomplete();
        }
        KeyCode::Enter => {
            submit_remote_enter_input(app, remote).await?;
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
            if app
                .inline_interactive_state
                .as_ref()
                .map(|p| p.preview)
                .unwrap_or(false)
            {
                app.inline_interactive_state = None;
                input::clear_input_for_escape(app);
            } else if !app.input.is_empty() {
                // A restored prompt is still a visible draft, not a reason to
                // cancel the resumed run. Clear it before considering Esc a
                // turn interrupt.
                input::clear_input_for_escape(app);
            } else if app.is_processing && app.has_pending_user_followup() {
                // The user typed a new prompt while this turn ran, then hit
                // Esc: stop this turn and run the new prompt next. The server
                // leaves an unsent soft interrupt queued on cancel, and the
                // follow-up recovery path sends it as the next turn. Auto-poke
                // stays on: this is a redirect, not "stop everything".
                remote
                    .cancel_with_reason("keyboard_escape_redirect")
                    .await?;
                app.remote_interrupt_ack_deadline =
                    Some(Instant::now() + std::time::Duration::from_secs(3));
                app.set_status_notice("Interrupting... sending your next prompt");
            } else if app.is_processing {
                let disabled_auto_poke = app.auto_poke_incomplete_todos
                    || app
                        .queued_messages
                        .iter()
                        .any(|message| app_mod::commands::is_poke_message(message));
                // Esc without a redirect pauses daemon-owned continuation until
                // the user sends a new prompt. Send the control before
                // cancellation reaches a turn boundary.
                remote.runtime_command("poke", vec!["pause".into()]).await?;
                remote.cancel_with_reason("keyboard_escape").await?;
                if disabled_auto_poke {
                    app_mod::commands::disable_auto_poke(app);
                    app.set_status_notice("Interrupting... Auto-poke paused");
                } else {
                    app.set_status_notice("Interrupting...");
                }
            } else {
                if modifiers.is_empty()
                    && app.inline_view_state.is_none()
                    && app.rewind_empty_escape(previous_empty_escape, Instant::now())
                {
                    open_remote_rewind(app, remote).await;
                    return Ok(());
                }
                app.follow_chat_bottom();
                input::clear_input_for_escape(app);
            }
        }
        _ => {}
    }

    Ok(())
}

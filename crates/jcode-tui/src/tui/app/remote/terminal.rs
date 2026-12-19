// Purpose: Drain bounded terminal event bursts and route focus, paste, mouse and key actions.
// Invariants: Keep scroll attribution and compacted history loading synchronized with the input event.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/terminal.rs
// ├── crates/jcode-tui-core/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/auth.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/input/redraw.rs
// ├── crates/jcode-tui/src/tui/app/model_context_countdown.rs
// ├── crates/jcode-tui/src/tui/app/remote/effort.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events.rs
// ├── crates/jcode-tui/src/tui/app/remote_scroll_delta.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_compacted_history.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_paging.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_storage_recovery.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/app/voice_input.rs
// ├── crates/jcode-tui/src/tui/app/window_account/remote.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/tui/terminal_events.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── external: crossterm [runtime]
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/remote/terminal.rs
// ├── crates/jcode-tui/src/tui/app/remote.rs
// ├── crates/jcode-tui/src/tui/app/remote/tick.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests/korean_input.rs
// └── crates/jcode-tui/src/tui/app/run_shell_remote_execution.rs
use super::*;

pub(in crate::tui::app) async fn handle_terminal_event(
    app: &mut App,
    terminal: &mut DefaultTerminal,
    remote: &mut RemoteConnection,
    event: Option<std::result::Result<Event, std::io::Error>>,
) -> Result<bool> {
    let mut needs_redraw = apply_terminal_event(app, terminal, remote, event).await?;
    // Coalesce bursts of already-buffered input (fast typing, key repeat,
    // scroll wheels) into a single frame instead of paying one full render per
    // event. Without this, typing faster than the frame rate queues events and
    // each one costs handle + full draw serially, which reads as input-line
    // lag. Mirrors the identical drain in `local::handle_terminal_event`.
    const MAX_DRAINED_EVENTS_PER_WAKE: usize = 32;
    for _ in 0..MAX_DRAINED_EVENTS_PER_WAKE {
        if let Ok(Some(event)) = crate::tui::terminal_events::try_read() {
            needs_redraw |= apply_terminal_event(app, terminal, remote, Some(Ok(event))).await?;
        } else {
            break;
        }
    }
    Ok(needs_redraw)
}

pub(super) async fn apply_terminal_event<B: Backend>(
    app: &mut App,
    _terminal: &mut Terminal<B>,
    remote: &mut RemoteConnection,
    event: Option<std::result::Result<Event, std::io::Error>>,
) -> Result<bool> {
    let mut needs_redraw = false;
    let mut input_attribution = crate::tui::ui::FrameInputAttribution {
        event: None,
        scroll_delta: None,
        model_picker_open: app
            .inline_interactive_state
            .as_ref()
            .is_some_and(|state| state.kind == crate::tui::PickerKind::Model),
    };
    match event {
        Some(Ok(Event::FocusGained)) => {
            crate::tui::reapply_configured_terminal_modes_after_focus();
            input_attribution.event = Some("focus_gained".to_string());
            needs_redraw |= app.set_client_focused(true);
            app.note_client_focus(true);
        }
        Some(Ok(Event::FocusLost)) => {
            input_attribution.event = Some("focus_lost".to_string());
            app.set_client_focused(false);
        }
        Some(Ok(Event::Key(key))) => {
            let key = jcode_tui_core::korean_input::normalize_key_event(key);
            // Start key-to-paint timing at the key read, not at dispatch.
            crate::tui::ui::note_key_event_read();
            input_attribution.event = Some(if app.remote_login.is_some() {
                "ssh_login_key".to_string()
            } else {
                format!("key:{:?}:{:?}", key.code, key.kind)
            });
            input_attribution.scroll_delta = key_scroll_delta(&key);
            app.note_client_interaction();
            let before_release =
                (key.kind == KeyEventKind::Release).then(|| app.key_release_visible_state());
            app.update_copy_badge_key_event(key);
            app.observe_voice_key_release(&key);
            if !app.handle_voice_key_event(&key)
                && matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat)
            {
                handle_remote_key_event(app, key, remote).await?;
                if let Some(selection) = app.pending_route_selection.take() {
                    app.cancel_pending_provider_failover("Provider auto-switch canceled");
                    app.pending_model_switch = None;
                    match remote.set_route_selection(selection.clone()).await {
                        Ok(id) => {
                            // Manual fallback offers use unrestricted SetRoute,
                            // but need the same exact acknowledgement fence as
                            // automatic failover before releasing their resend.
                            if app.pending_fallback_resend.is_some() {
                                app.pending_automatic_failover_route = Some(selection);
                                app.pending_automatic_failover_request_id = Some(id);
                                app.pending_automatic_failover_started = Some(Instant::now());
                            }
                            app.remote_model_switch_in_flight = true;
                            forward_pending_reasoning_effort(app, remote).await;
                        }
                        Err(error) => {
                            app.pending_reasoning_effort = None;
                            if let Some(payload) = app.pending_fallback_resend.take() {
                                app.restore_failover_payload(payload);
                            }
                            app.push_display_message(DisplayMessage::error(format!(
                                "Failed to request model switch: {}",
                                error
                            )));
                            app.set_status_notice("Model switch failed");
                        }
                    }
                } else if let Some(spec) = app.pending_model_switch.take() {
                    app.cancel_pending_provider_failover("Provider auto-switch canceled");
                    match remote.set_model(&spec).await {
                        Ok(_) => {
                            app.remote_model_switch_in_flight = true;
                            forward_pending_reasoning_effort(app, remote).await;
                        }
                        Err(error) => {
                            app.pending_reasoning_effort = None;
                            app.push_display_message(DisplayMessage::error(format!(
                                "Failed to request model switch: {}",
                                error
                            )));
                            app.set_status_notice("Model switch failed");
                        }
                    }
                }
                if let Some(selection) = app.pending_account_picker_action.take()
                    && let Some(command) =
                        crate::tui::app::auth::account_command_from_inline_action(&selection)
                    && let Err(error) = app
                        .execute_window_account_command_remote(command, remote)
                        .await
                {
                    app.push_display_message(DisplayMessage::error(format!(
                        "Failed to update this window's account: {error}"
                    )));
                }
            }
            needs_redraw =
                before_release.is_none_or(|before| before != app.key_release_visible_state());
            needs_redraw |= dispatch_compacted_history_load(app, remote).await;
        }
        Some(Ok(Event::Paste(text))) => {
            input_attribution.event = Some(format!("paste:{}", text.len()));
            app.note_client_interaction();
            app.handle_paste(text);
            needs_redraw = true;
        }
        Some(Ok(Event::Mouse(mouse))) => {
            input_attribution.event = Some(format!("mouse:{:?}", mouse.kind));
            input_attribution.scroll_delta = mouse_scroll_delta(&mouse);
            if !matches!(mouse.kind, MouseEventKind::Moved) {
                app.note_client_interaction();
                app.handle_mouse_event(mouse);
                needs_redraw = true;
                needs_redraw |= dispatch_compacted_history_load(app, remote).await;
            }
        }
        Some(Ok(Event::Resize(_, _))) => {
            input_attribution.event = Some("resize".to_string());
            needs_redraw = app.should_redraw_after_resize();
        }
        Some(Err(error)) => {
            input_attribution.event = Some(format!("event_error:{}", error));
        }
        _ => {
            input_attribution.event = Some("none".to_string());
        }
    }
    crate::tui::ui::set_frame_input_attribution(input_attribution);
    Ok(needs_redraw)
}

pub(super) async fn dispatch_compacted_history_load(
    app: &mut App,
    remote: &mut RemoteConnection,
) -> bool {
    let Some(visible_messages) = app.take_pending_compacted_history_load() else {
        return false;
    };
    let recent_history = app.recent_history_window_active();
    match remote
        .get_compacted_history(visible_messages, recent_history)
        .await
    {
        Ok(id) => {
            if recent_history {
                app.recent_history_paging.request =
                    Some((id, app.display_messages_version, visible_messages));
            }
            true
        }
        Err(error) => {
            app.restore_pending_compacted_history_load(visible_messages);
            app.set_status_notice(format!("Failed to request older history: {}", error));
            true
        }
    }
}

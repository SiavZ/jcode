// Purpose: Route bus completions and socket reads to client handlers and drain follow-ups.
// Invariants: Handle screen controls and SSH navigation before general events. Stop reconnecting after fatal protocol errors.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/dispatch.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/bus/payloads.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/cloud_environment.rs
// ├── crates/jcode-tui/src/tui/app/commands.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/dictation.rs
// ├── crates/jcode-tui/src/tui/app/input/paste_completion.rs
// ├── crates/jcode-tui/src/tui/app/jarvis.rs
// ├── crates/jcode-tui/src/tui/app/jarvis_listen/poll.rs
// ├── crates/jcode-tui/src/tui/app/local/events.rs
// ├── crates/jcode-tui/src/tui/app/model_context_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/model_context_usage_cards.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/readiness.rs
// ├── crates/jcode-tui/src/tui/app/productivity.rs
// ├── crates/jcode-tui/src/tui/app/remote.rs
// ├── crates/jcode-tui/src/tui/app/remote/debug.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch/transcript.rs
// ├── crates/jcode-tui/src/tui/app/remote/latency.rs
// ├── crates/jcode-tui/src/tui/app/remote/login_completion.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_event_handlers.rs
// ├── crates/jcode-tui/src/tui/app/remote/ssh_sessions.rs
// ├── crates/jcode-tui/src/tui/app/remote_followups.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_maintenance.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/swarm_navigation/actions.rs
// ├── crates/jcode-tui/src/tui/app/tasks_dialog_stop.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/app/voice_input.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/jarvis.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── crates/jcode-tui/src/tui/visual_debug.rs
// ├── external: ratatui [runtime]
// └── external: tokio [runtime]
use super::*;

pub(in crate::tui::app) async fn handle_bus_event(
    app: &mut App,
    remote: &mut RemoteConnection,
    bus_event: std::result::Result<BusEvent, tokio::sync::broadcast::error::RecvError>,
) -> bool {
    match bus_event {
        Ok(BusEvent::UsageReport(results)) => {
            app.handle_usage_report(results);
            let _ = remote.request_account_usage_now(false).await;
            true
        }
        Ok(BusEvent::ClipboardPasteCompleted(result)) => {
            app.handle_clipboard_paste_completed(result)
        }
        Ok(BusEvent::ModelRefreshCompleted(result)) => {
            app.handle_model_refresh_completed(result);
            true
        }
        Ok(BusEvent::UiActivity(activity)) => {
            crate::tui::app::local::handle_ui_activity(app, activity)
        }
        Ok(BusEvent::GitStatusCompleted(result)) => {
            crate::tui::app::commands::handle_git_status_completed(app, result);
            true
        }
        Ok(BusEvent::ProductivityReportReady(event)) => {
            app.handle_productivity_report_ready(event);
            true
        }
        Ok(BusEvent::MermaidRenderCompleted) => true,
        Ok(BusEvent::GitInfoRefreshed) => true,
        Ok(BusEvent::ClientBinaryChanged) => app.maybe_hot_reload_onto_new_binary(),
        Ok(BusEvent::UsageReportProgress(progress)) => {
            app.handle_usage_report_progress(progress);
            true
        }
        Ok(BusEvent::SavedAccountLoginCompleted(completion)) => {
            login_completion::handle_saved_account_login_completed_event(app, remote, completion)
                .await
        }
        Ok(BusEvent::LoginCompleted(login)) => {
            login_completion::handle_login_completed_event(app, remote, login).await
        }
        Ok(BusEvent::OnboardingModelValidated(result)) => {
            app.handle_onboarding_model_validated(result)
        }
        Ok(BusEvent::UpdateStatus(status)) => {
            app.handle_update_status(status);
            true
        }
        Ok(BusEvent::SessionUpdateStatus(status)) => {
            app.handle_session_update_status(status);
            true
        }
        Ok(BusEvent::DictationCompleted {
            dictation_id,
            session_id,
            text,
            mode,
        }) => {
            if !app.owns_dictation_event(&dictation_id, session_id.as_deref()) {
                return false;
            }
            match remote.send_transcript(text, mode).await {
                Ok(()) => app.mark_dictation_delivered(),
                Err(error) => app.handle_dictation_failure(error.to_string()),
            }
            true
        }
        Ok(BusEvent::DictationFailed {
            dictation_id,
            session_id,
            message,
        }) => {
            if !app.owns_dictation_event(&dictation_id, session_id.as_deref()) {
                return false;
            }
            app.handle_dictation_failure(message);
            true
        }
        Ok(BusEvent::VoiceInputWake) if crate::tui::jarvis::always_on() => {
            app.poll_jarvis_listening(remote).await
        }
        Ok(BusEvent::VoiceInputWake) => match app.poll_voice_input() {
            crate::tui::app::voice_input::VoicePoll::Idle => false,
            crate::tui::app::voice_input::VoicePoll::Changed => true,
            crate::tui::app::voice_input::VoicePoll::Transcript(text) => {
                if let Err(error) = submit_remote_voice_transcript(app, remote, &text).await {
                    app.push_display_message(DisplayMessage::error(format!(
                        "Failed to send voice transcript: {error}"
                    )));
                    app.set_status_notice("Voice transcript not sent");
                }
                process_remote_followups(app, remote).await;
                true
            }
        },
        _ => false,
    }
}

pub(in crate::tui::app) async fn handle_remote_event<B: Backend>(
    app: &mut App,
    terminal: &mut Terminal<B>,
    remote: &mut RemoteConnection,
    state: &mut RemoteRunState,
    event: RemoteRead,
) -> Result<(RemoteEventOutcome, bool)> {
    match event {
        RemoteRead::Event(ref event) if remote.handle_screen_control_event(event) => {
            Ok((RemoteEventOutcome::Continue, false))
        }
        RemoteRead::Event(ServerEvent::ToolCall {
            session_id,
            call_id,
            name,
            input,
        }) => {
            if name == "speak" {
                app.jarvis_call(remote, session_id, call_id, input);
            } else if name == "screen_context" {
                remote.screen_context_call(session_id, call_id, input);
            } else {
                app.cloud_environment_call(remote, session_id, call_id, name, input);
            }
            Ok((RemoteEventOutcome::Continue, false))
        }
        RemoteRead::Disconnected(reason) => {
            app.reset_tasks_connection();
            app.reset_swarm_navigation_connection();
            remote.stop_screen_context();
            app.cancel_jarvis_speech();
            app.jarvis_listener.detach();
            app.revoke_cloud_environment();
            if let RemoteDisconnectReason::Protocol(error) = &reason {
                let detail = format_disconnect_reason(&reason);
                crate::logging::error(&format!(
                    "Remote protocol error is not retryable; stopping reconnect loop: {}",
                    error
                ));
                app.push_display_message(DisplayMessage::error(format!(
                    "Remote protocol error. Stopped reconnecting to avoid replaying a large/corrupt session repeatedly. {}\n\nTry starting a fresh session, or resume after reducing/removing oversized tool output from the session history.",
                    detail
                )));
                app.set_status_notice("Remote protocol error");
                app.is_processing = false;
                app.status = ProcessingStatus::Idle;
                return Ok((RemoteEventOutcome::Quit, true));
            }
            handle_disconnect(app, state, Some(reason));
            Ok((RemoteEventOutcome::Reconnect, true))
        }
        RemoteRead::Event(ServerEvent::Reloading { new_socket: _ }) => {
            state.server_reload_in_progress = true;
            state.reload_recovery_attempted = false;
            state.last_disconnect_reason = Some("server reload in progress".to_string());
            let needs_redraw =
                handle_server_event(app, ServerEvent::Reloading { new_socket: None }, remote);
            process_remote_followups(app, remote).await;
            Ok((RemoteEventOutcome::Continue, needs_redraw))
        }
        // No restart is coming: stop waiting for one, and take the history that
        // was put off for it without asking for the same reload again.
        RemoteRead::Event(
            event @ ServerEvent::ReloadProgress {
                success: Some(false),
                ..
            },
        ) => {
            state.server_reload_in_progress = false;
            state.last_disconnect_reason = None;
            app.server_auto_reload_attempts = MAX_AUTO_SERVER_RELOADS;
            let needs_redraw = handle_server_event(app, event, remote);
            if !remote.has_loaded_history() {
                remote.request_history().await?;
            }
            process_remote_followups(app, remote).await;
            Ok((RemoteEventOutcome::Continue, needs_redraw))
        }
        RemoteRead::Event(ServerEvent::ClientDebugRequest { id, command }) => {
            // Frame-oriented debug commands used to enable visual debugging and
            // immediately read the frame buffer. On the first request the buffer
            // is still empty because no draw has happened since enabling capture.
            // Render once before producing the response so callers always receive
            // the current TUI state rather than "no frames captured".
            if debug_command_needs_current_frame(&command) {
                crate::tui::visual_debug::enable();
                if let Err(error) = terminal.draw(|frame| crate::tui::ui::draw(frame, app)) {
                    let output = format!("ERR: failed to capture current frame: {error}");
                    let _ = remote.send_client_debug_response(id, output).await;
                    return Ok((RemoteEventOutcome::Continue, false));
                }
            }
            let output = handle_debug_command(app, &command, remote).await;
            let _ = remote.send_client_debug_response(id, output).await;
            process_remote_followups(app, remote).await;
            // A forced hibernation needs the regular completed-frame renderer,
            // not a debug-only draw, and should not wait for a periodic tick.
            Ok((RemoteEventOutcome::Continue, command.trim() == "hibernate"))
        }
        RemoteRead::Event(ServerEvent::Transcript { text, mode }) => {
            if let Err(error) = apply_remote_transcript_event(app, remote, text, mode).await {
                app.push_display_message(DisplayMessage::error(format!(
                    "Failed to apply transcript: {}",
                    error
                )));
                app.set_status_notice("Transcript failed");
            }
            process_remote_followups(app, remote).await;
            Ok((RemoteEventOutcome::Continue, true))
        }
        RemoteRead::Event(server_event) => {
            if ssh_sessions::handle_event(app, remote, &server_event).await? {
                return Ok((RemoteEventOutcome::Continue, true));
            }
            let needs_redraw = handle_server_event(app, server_event, remote);
            ssh_sessions::after_event(app, remote).await?;
            process_remote_followups(app, remote).await;
            Ok((RemoteEventOutcome::Continue, needs_redraw))
        }
    }
}

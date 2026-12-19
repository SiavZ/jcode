// Purpose: Apply identity changes, rename and reload progress and older transcript pages.
// Invariants: Reject inactive session pages and stale page identifiers before replacing visible history.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/server_events/session.rs
// ├── crates/jcode-app-core/src/lib.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/agent_profiles.rs
// ├── crates/jcode-tui/src/tui/app/cloud_environment.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/input/streaming.rs
// ├── crates/jcode-tui/src/tui/app/jarvis.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_switch.rs
// ├── crates/jcode-tui/src/tui/app/rewind.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_compacted_history.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_paging.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// └── crates/jcode-tui/src/tui/session_picker.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/remote/server_events/session.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events.rs
// └── crates/jcode-tui/src/tui/app/remote/server_events/history/session.rs
use super::*;

pub(super) fn reset_session_usage(app: &mut App, remote: &mut impl RemoteEventState) {
    app.clear_live_usage_state();
    app.cost = Default::default();
    app.token_accounting = Default::default();
    app.kv_cache = Default::default();
    app.remote_total_tokens = None;
    app.remote_token_usage_totals = None;
    remote.reset_call_output_tokens_seen();
}

pub(super) fn handle(
    app: &mut App,
    event: ServerEvent,
    remote: &mut impl RemoteEventState,
) -> bool {
    match event {
        ServerEvent::SessionId { session_id } => {
            if !app.prompt_history_switch_accepts(&session_id, None) {
                return false;
            }
            app.jarvis_session_changed(&session_id);
            if app.remote_session_id.as_ref() != Some(&session_id) {
                // SessionId may precede History, which then sees the new ID.
                if app.remote_session_id.is_some() {
                    reset_session_usage(app, remote);
                }
                app.remote_available_service_tiers = None;
                app.invalidate_rewind_ui();
                app.invalidate_agent_profile_ui();
            }
            remote.set_session_id(session_id.clone());
            app.set_remote_prompt_history_session(&session_id);
            app.cloud_environment_session_changed(&session_id);
            app.remote_session_id = Some(session_id.clone());
            crate::set_current_session(&session_id);
            if app.client_focused() {
                app.note_client_focus(true);
            } else {
                app.note_client_session_only();
            }
            app.update_terminal_title();
            false
        }
        ServerEvent::SessionCloseRequested { reason } => {
            app.push_display_message(DisplayMessage::system(format!(
                "Session close requested by coordinator: {reason}"
            )));
            app.set_status_notice("Session close requested by coordinator".to_string());
            app.should_quit = true;
            true
        }
        ServerEvent::SessionRenamed {
            session_id,
            title,
            display_title,
        } => {
            crate::tui::session_picker::invalidate_session_list_cache();
            let active_session_id = app
                .remote_session_id
                .as_deref()
                .or(app.resume_session_id.as_deref())
                .unwrap_or(app.session.id.as_str());
            if active_session_id == session_id {
                app.session.rename_title(title.clone());
                if title.is_none()
                    && app.session.title.is_none()
                    && display_title != app.session.display_name()
                {
                    app.session.title = Some(display_title.clone());
                }
                app.update_terminal_title();
                if title.is_some() {
                    app.push_display_message(DisplayMessage::system(format!(
                        "Renamed session to {}.",
                        display_title
                    )));
                    app.set_status_notice("Session renamed");
                } else {
                    app.push_display_message(DisplayMessage::system(format!(
                        "Cleared custom name. Session title is now {}.",
                        display_title
                    )));
                    app.set_status_notice("Session name cleared");
                }
                true
            } else {
                false
            }
        }
        ServerEvent::Reloading { .. } => {
            app.scheduled_reload_recoveries.clear();
            app.append_reload_message("🔄 Server reload initiated...");
            // In-process server reloads (self-dev build-reload) keep the same
            // server PID and never disconnect this client, so the reconnect-time
            // client re-exec never fires. If a newer client binary is on disk and
            // we are idle, re-exec now so client-side (TUI) changes also take
            // effect. No-op for non-selfdev sessions or when already current.
            app.maybe_self_reload_after_server_reload()
        }
        ServerEvent::ReloadProgress {
            step,
            message,
            success,
            output,
        } => {
            let mut content = if let Some(ok) = success {
                let status_icon = if ok { "✓" } else { "✗" };
                format!("[{}] {} {}", step, status_icon, message)
            } else {
                format!("[{}] {}", step, message)
            };

            if let Some(out) = output
                && !out.is_empty()
            {
                content.push('\n');
                for line in out.lines() {
                    content.push_str("  ");
                    content.push_str(line);
                    content.push('\n');
                }
            }

            app.append_reload_message(&content);

            if step == "verify" || step == "git" {
                app.reload_info.push(message.clone());
            }

            app.status_notice = Some((format!("Reload: {}", message), std::time::Instant::now()));
            false
        }
        ServerEvent::CompactedHistory {
            id,
            session_id,
            messages,
            images,
            compacted_total,
            compacted_visible,
            compacted_remaining,
            compacted_hidden_prompts,
            ..
        } => {
            if app.remote_session_id.as_deref() != Some(session_id.as_str()) {
                crate::logging::info(&format!(
                    "Ignoring compacted history for inactive session {}",
                    session_id
                ));
                return false;
            }
            if !app.accept_recent_history_response(id) {
                return false;
            }
            let mut restored_messages: Vec<_> = messages
                .into_iter()
                .map(|msg| DisplayMessage {
                    role: msg.role,
                    content: msg.content,
                    tool_calls: msg.tool_calls.unwrap_or_default(),
                    duration_secs: None,
                    title: None,
                    tool_data: msg.tool_data,
                })
                .collect();
            for message in &mut restored_messages {
                message.normalize_jarvis_role();
            }
            if !app.recent_history_page_contains_visible_tail(
                &mut restored_messages,
                compacted_visible,
            ) {
                return false;
            }
            app.apply_compacted_history_window(
                restored_messages,
                images,
                compacted_total,
                compacted_visible,
                compacted_remaining,
                compacted_hidden_prompts,
            );
            true
        }

        _ => false,
    }
}

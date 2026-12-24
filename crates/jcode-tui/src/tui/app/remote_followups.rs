// Purpose: Prioritize pending controls, reloads, retries, split prompts and queued messages after remote events.
// Invariants: Respect history and rewind gates and return unsent messages and reminders to the queue.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote_followups.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/auth_claude_cli_control.rs
// ├── crates/jcode-tui/src/tui/app/cloud_environment.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud/handoff.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/input/followups.rs
// ├── crates/jcode-tui/src/tui/app/jarvis.rs
// ├── crates/jcode-tui/src/tui/app/model_context_failover_notices.rs
// ├── crates/jcode-tui/src/tui/app/model_context_recovery_log.rs
// ├── crates/jcode-tui/src/tui/app/prepared_recovery.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch/split.rs
// ├── crates/jcode-tui/src/tui/app/remote/queue_recovery.rs
// ├── crates/jcode-tui/src/tui/app/remote/queued.rs
// ├── crates/jcode-tui/src/tui/app/remote_followups/idle_send.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_maintenance.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_storage_recovery.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// └── crates/jcode-tui/src/tui/backend.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/remote_followups.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud_tests/auto_recovery.rs
// ├── crates/jcode-tui/src/tui/app/remote.rs
// ├── crates/jcode-tui/src/tui/app/remote/dispatch.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect/attach.rs
// ├── crates/jcode-tui/src/tui/app/remote/turn_identity_tests/rejections.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests/client_reload_safety.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests/history.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests/reload.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests/submission.rs
// ├── crates/jcode-tui/src/tui/app/tests/attachment_redirect/redirect_recovery.rs
// ├── crates/jcode-tui/src/tui/app/tests/credentials_changed_resend/account_switch_retry.rs
// ├── crates/jcode-tui/src/tui/app/tests/held_retry_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/tests/idle_soft_interrupt_cancel.rs
// ├── crates/jcode-tui/src/tui/app/tests/idle_soft_interrupt_cancel/clear_ack.rs
// ├── crates/jcode-tui/src/tui/app/tests/interleave_images_guard.rs
// ├── crates/jcode-tui/src/tui/app/tests/queued_commands.rs
// ├── crates/jcode-tui/src/tui/app/tests/reload_recovery_replay.rs
// ├── crates/jcode-tui/src/tui/app/tests/reload_recovery_replay/reload_delivery.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/interrupted_followups.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/post_connect_recovery.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_05.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_failover_routes.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_failover_routes/fallback_offers.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_failover_routes/route_confirmation.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_feedback_roles.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/spawn_restoration.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_03/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_boundaries.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_02/remote_prompt_keys.rs
// ├── crates/jcode-tui/src/tui/app/tests/serverless_local_resume.rs
// └── crates/jcode-tui/src/tui/app/tests/serverless_local_resume/rejections.rs
//! Remote follow-up processing.

use super::*;

#[path = "remote_followups/idle_send.rs"]
mod idle_send;

pub(in super::super) async fn process_remote_followups(
    app: &mut App,
    remote: &mut RemoteConnection,
) {
    if let Err(error) = app.send_pending_claude_cli_controls(remote).await {
        app.fail_claude_cli_control(error.to_string());
    }
    if app.claude_cli_activation_pending() {
        return;
    }
    // Queued work must not race a restore whose History has not settled.
    if (app.rewind_ui.restore_request.is_some() || app.rewind_ui.replaced_session.is_some())
        && !app.pending_server_reload
    {
        return;
    }
    if app
        .remote_queue_retry_not_before
        .is_some_and(|deadline| Instant::now() < deadline)
    {
        return;
    }
    app.remote_queue_retry_not_before = None;
    if app.prepare_local_tools(remote).await.is_err() {
        app.revoke_cloud_environment();
        return;
    }
    if app.cloud_handoff_blocks_work() {
        return;
    }
    if app.pending_provider_failover.is_some()
        || !app.pending_account_requests.is_empty()
        || app.pending_automatic_failover_route.is_some()
        || app.pending_automatic_failover_request_id.is_some()
        || (app.pending_route_selection.is_some() && app.pending_fallback_resend.is_some())
        || (app.remote_model_switch_in_flight && app.pending_fallback_resend.is_some())
    {
        return;
    }
    // A pending *server* reload must be dispatched even when the bootstrap
    // History payload was intentionally deferred. The runtime-identity /
    // stale-binary guard in the History handler sets `pending_server_reload =
    // true` and returns WITHOUT marking history as loaded, by design: we want to
    // reload the server before applying any session state. If the
    // `has_loaded_history` gate below ran first, the reload would never fire,
    // history would stay unloaded forever, and every typed prompt would be stuck
    // behind "Loading session..." until the user restarted (server/client binary
    // mismatch reload-handoff stall).
    // A catalog History can repeat the update hint while a prompt waits for
    // admission. A notice alone must not consume the only wakeup on expiry.
    if app.pending_server_reload
        && !app.is_processing
        && dispatch_pending_server_reload(app, remote).await
    {
        return;
    }

    // Drain Subscribe's History before sending the staged startup prompt.
    // Both directions can carry large image payloads: awaiting a prompt write
    // here would prevent this event loop from reading History while the server
    // is still writing it, deadlocking both peers on socket backpressure.
    if !remote.has_loaded_history() || app.prompt_history_scope.switch_pending {
        note_startup_submit_deferred(app, "remote history not loaded yet");
        return;
    }

    // Esc redirected to a pending prompt: the server sends Done before
    // Interrupted. Sending now would let the late Interrupted end the new turn.
    if app.awaiting_remote_interrupt_ack() {
        return;
    }

    let _ = recover_stranded_soft_interrupts(app, remote).await;
    if app.soft_interrupt_recovery_in_flight() {
        return;
    }

    if app.pending_queued_dispatch {
        note_startup_submit_deferred(app, "pending_queued_dispatch in progress");
        return;
    }

    if app.dispatch_local_resume(remote).await {
        return;
    }

    if !app.remote_model_switch_in_flight
        && !app.is_processing
        && let Some(payload) = app.pending_fallback_resend.take()
    {
        // A fallback offer was accepted and the server confirmed the route
        // switch: resend the failed turn's payload on the new route. The
        // original user message is already in the transcript from the failed
        // attempt, so do not echo it again; just clear the input box if the
        // error path restored the prompt there.
        if let Some(raw_input) = payload.raw_input.as_deref()
            && app.input == raw_input
        {
            app.input.clear();
            app.cursor_pos = 0;
        }
        app.last_submitted_input = payload.raw_input.clone();
        crate::logging::info("Resending failed turn after accepted fallback route switch");
        app.log_recovery_event(
            crate::logging::LogLevel::Info,
            "RECOVERY_FALLBACK_DISPATCH",
            "route_confirmed",
        );
        let recovery_payload = payload.clone();
        let resend = begin_remote_send(
            app,
            remote,
            payload.content,
            payload.images,
            payload.is_system,
            payload.system_reminder,
            payload.auto_retry,
            payload.retry_attempts.saturating_add(1),
        )
        .await;
        let account_notice = app.finish_account_retry_notice(resend.is_ok());
        if let Err(error) = resend {
            app.log_recovery_event(
                crate::logging::LogLevel::Warn,
                "RECOVERY_FALLBACK_SEND_FAILED",
                "transport_write_failed",
            );
            app.restore_failover_payload(recovery_payload);
            app.push_display_message(DisplayMessage::error(format!(
                "Failed to resend after fallback switch: {}",
                error
            )));
            app.set_status_notice("Fallback resend failed");
        } else if !payload.is_system && !account_notice {
            app.push_display_message(DisplayMessage::system(
                "Retrying your message after switching routes. No need to send it again.",
            ));
        }
        return;
    }

    if !app.remote_model_switch_in_flight
        && !app.auth_catalog_refresh_pending
        && !app.is_processing
        && let Some(prepared) = app.pending_prompt_after_model_switch.take()
    {
        if let Err(error) = submit_prepared_remote_input(app, remote, prepared).await {
            app.push_display_message(DisplayMessage::error(format!(
                "Failed to submit prompt after model switch: {}",
                error
            )));
            app.set_status_notice("Queued prompt failed");
        }
        return;
    }

    // Now that history is loaded (guaranteed by the gate above), dispatch any
    // prompt that the user submitted during the pre-history window. Submitting
    // it earlier would have been clobbered by the bootstrap History payload's
    // `session_changed` clear; deferring here fixes the intermittent
    // "first prompt vanishes / weird render" bug.
    if !app.is_processing
        && let Some(prepared) = app.pending_prompt_before_history.take()
    {
        crate::logging::info(
            "Dispatching prompt that was held until remote history finished loading",
        );
        if let Err(error) = submit_prepared_remote_input(app, remote, prepared).await {
            app.push_display_message(DisplayMessage::error(format!(
                "Failed to submit prompt after session load: {}",
                error
            )));
            app.set_status_notice("Prompt failed");
        }
        return;
    }

    let synthetic_startup_dispatch = app.is_processing
        // Only a locally staged send is synthetic. A resumed/external turn
        // has no request id either, and its resume marker is cleared as soon
        // as live stream events arrive. Never demote that running turn just
        // because a follow-up is queued.
        && matches!(app.status, ProcessingStatus::Sending)
        && app.current_message_id.is_none()
        && app.remote_resume_activity.is_none()
        && (app.submit_input_on_startup
            || !app.queued_messages.is_empty()
            || !app.hidden_queued_system_messages.is_empty());

    if synthetic_startup_dispatch {
        crate::logging::info(
            "Dispatching restored startup/queued followup without active remote message id",
        );
        app.is_processing = false;
        app.status = ProcessingStatus::Idle;
        app.processing_started = None;
        app.clear_visible_turn_started();
        app.replay_processing_started_ms = None;
        app.replay_elapsed_override = None;
    }

    if app.submit_input_on_startup && !app.is_processing {
        if !app.restore_remote_replay_skill() {
            return;
        }
        // A split child's History can precede the capability Pong. Keep
        // auto-submit armed until we can distinguish an old daemon from a
        // connection that is still starting up.
        input::promote_dropped_images(app);
        let video_error = remote.video_send_error(&app.pending_images);
        if video_error.is_some() && remote.video_capability_pending() {
            note_startup_submit_deferred(app, "waiting for video support");
            return;
        }
        app.submit_input_on_startup = false;
        app.startup_submit_deferred_reason = None;
        if let Some(reason) = video_error {
            app.push_display_message(DisplayMessage::error(reason));
            return;
        }
        if !app.input.is_empty() || !app.pending_images.is_empty() {
            crate::logging::info(&format!(
                "Startup auto-submit firing: input_chars={} pending_images={}",
                app.input.chars().count(),
                app.pending_images.len(),
            ));
            // Dropped paths were promoted above; promoting again is a no-op.
            let mut prepared = input::take_prepared_input(app);
            if let Some((_, original)) = app.last_submitted_draft.take()
                && original.raw_input == prepared.raw_input
                && original.images == prepared.images
            {
                prepared = original;
            }
            if let Err(error) = submit_prepared_remote_input(app, remote, prepared).await {
                crate::logging::warn(&format!("Startup auto-submit failed: {error}"));
                app.push_display_message(DisplayMessage::error(format!(
                    "Failed to submit startup prompt: {}",
                    error
                )));
                app.set_status_notice("Startup prompt failed");
            }
            return;
        } else {
            crate::logging::warn(
                "Startup auto-submit skipped: submit flag was set but input and pending images are both empty",
            );
        }
    } else if app.submit_input_on_startup && app.is_processing {
        note_startup_submit_deferred(app, "session still processing (is_processing=true)");
    }

    if app.pending_background_client_reload.is_some() && !app.is_processing {
        app.maybe_finish_background_client_reload();
        return;
    }

    if app.pending_split_request && !app.is_processing {
        app.pending_split_request = false;
        let flow_label = app
            .pending_split_label
            .clone()
            .unwrap_or_else(|| "Split".to_string());
        begin_remote_split_launch(app, &flow_label);
        let feedback_role = match flow_label.to_ascii_lowercase().as_str() {
            "review" | "autoreview" | "judge" | "autojudge" => {
                Some(flow_label.to_ascii_lowercase())
            }
            _ => None,
        };
        if let Err(error) = remote.split_feedback(feedback_role).await {
            finish_remote_split_launch(app);
            let had_startup = app.pending_split_startup_message.take().is_some();
            app.pending_split_parent_session_id = None;
            let had_prompt = app.pending_split_prompt.take().is_some();
            let label = app.pending_split_label.take();
            app.pending_split_model_override = None;
            app.pending_split_provider_key_override = None;
            let flow_label = label.unwrap_or(flow_label);
            app.push_display_message(DisplayMessage::error(format!(
                "Failed to launch {} session: {}",
                flow_label.to_lowercase(),
                error
            )));
            if had_startup || had_prompt {
                app.set_status_notice(format!("{} launch failed", flow_label));
            }
        }
        return;
    }

    if app.pending_transfer_request && !app.is_processing {
        app.pending_transfer_request = false;
        let flow_label = app
            .pending_split_label
            .clone()
            .unwrap_or_else(|| "Transfer".to_string());
        begin_remote_split_launch(app, &flow_label);
        if let Err(error) = remote.transfer().await {
            finish_remote_split_launch(app);
            let label = app.pending_split_label.take().unwrap_or(flow_label);
            app.push_display_message(DisplayMessage::error(format!(
                "Failed to launch {} session: {}",
                label.to_lowercase(),
                error
            )));
            app.set_status_notice(format!("{} launch failed", label));
        }
        return;
    }

    if app.interleave_message.is_some()
        && let Some(reason) = remote.video_send_error(&app.interleave_images)
    {
        app.set_status_notice(reason);
        return;
    }

    if app.is_processing {
        if let Some(interleave_msg) = app.interleave_message.take()
            && (!interleave_msg.trim().is_empty() || !app.interleave_images.is_empty())
        {
            let interleave_images = std::mem::take(&mut app.interleave_images);
            let msg_clone = interleave_msg.clone();
            let images_clone = interleave_images.clone();
            match remote
                .soft_interrupt(interleave_msg, interleave_images, false)
                .await
            {
                Err(e) => {
                    app.push_display_message(DisplayMessage::error(format!(
                        "Failed to queue soft interrupt: {}",
                        e
                    )));
                }
                Ok(request_id) => {
                    app.track_pending_soft_interrupt_with_images(
                        request_id,
                        msg_clone,
                        images_clone,
                    );
                }
            }
        }
        return;
    }

    if hold_unsupported_video(app, remote) {
        return;
    }
    if !app.queued_commands.is_empty() {
        run_next_queued_remote_command(app, remote).await;
        return;
    }

    idle_send::dispatch_idle_followup(app, remote).await;
}

/// A queued clip may have crossed a reconnect. Hold it before dequeue and
/// echo, not in the automatic write-retry loop. Ctrl+Up can still recall it.
pub(super) fn hold_unsupported_video(app: &mut App, remote: &RemoteConnection) -> bool {
    let images = if app.queued_commands.is_empty() {
        &app.queued_message_images
    } else if let Some(attachments) = app.queued_command_attachments.first() {
        attachments
    } else {
        return false;
    };
    if let Some(reason) = remote.video_send_error(images) {
        app.set_status_notice(reason);
        return true;
    }
    false
}

// Purpose: Send prepared prompts and shell requests while retaining retry and startup state.
// Invariants: Prepare local tools first and restore the draft with its images if a write fails. Defer prompts until history loads.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/input_dispatch.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/util.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud/handoff.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/input/reasoning_region.rs
// ├── crates/jcode-tui/src/tui/app/input_images.rs
// ├── crates/jcode-tui/src/tui/app/jarvis.rs
// ├── crates/jcode-tui/src/tui/app/misc_ui/throughput.rs
// ├── crates/jcode-tui/src/tui/app/model_context_budget.rs
// ├── crates/jcode-tui/src/tui/app/pending_actions.rs
// ├── crates/jcode-tui/src/tui/app/prepared_recovery.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch/split.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch/ssh_slash_tests.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch/transcript.rs
// ├── crates/jcode-tui/src/tui/app/retry_policy.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_display_stats.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/jarvis.rs
// ├── external: anyhow [runtime]
// └── external: crossterm [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/remote/input_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/remote.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch/split.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch/transcript.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/enter.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/planning_commands.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/workflow_commands.rs
// ├── crates/jcode-tui/src/tui/app/remote/retry.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/history/transcript.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/model_changed.rs
// ├── crates/jcode-tui/src/tui/app/remote/ssh_sessions.rs
// ├── crates/jcode-tui/src/tui/app/remote/terminal.rs
// ├── crates/jcode-tui/src/tui/app/remote/tick/idle.rs
// ├── crates/jcode-tui/src/tui/app/remote/turn_identity_tests/rejections.rs
// ├── crates/jcode-tui/src/tui/app/remote_followups.rs
// ├── crates/jcode-tui/src/tui/app/remote_followups/idle_send.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests/submission.rs
// ├── crates/jcode-tui/src/tui/app/tests/attachment_redirect/redirect_recovery.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_image_provenance.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_image_provenance/image_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_image_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/reload_recovery_replay.rs
// ├── crates/jcode-tui/src/tui/app/tests/reload_recovery_replay/reload_delivery.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/remote_debug_commands.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_05.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/pending_model_switch.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_boundaries.rs
// ├── crates/jcode-tui/src/tui/app/tests/voice_input.rs
// ├── crates/jcode-tui/src/tui/app/tests/voice_input/voice_history.rs
// └── crates/jcode-tui/src/tui/app/tui_lifecycle.rs
use super::super::{PendingRemoteMessage, PendingSplitPrompt};
use super::*;
#[cfg(test)]
use crate::tui::app as app_mod;

#[expect(
    clippy::too_many_arguments,
    reason = "remote send needs explicit message payload, reminders, retry metadata, and image attachments"
)]
pub(in crate::tui::app) async fn begin_remote_send(
    app: &mut App,
    remote: &mut RemoteConnection,
    content: String,
    images: Vec<(String, String)>,
    is_system: bool,
    system_reminder: Option<String>,
    auto_retry: bool,
    retry_attempts: u8,
) -> Result<u64> {
    begin_remote_send_with_origin(
        app,
        remote,
        content,
        images,
        is_system,
        system_reminder,
        auto_retry,
        retry_attempts,
        false,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub(in crate::tui::app) async fn begin_remote_send_with_origin(
    app: &mut App,
    remote: &mut RemoteConnection,
    content: String,
    images: Vec<(String, String)>,
    is_system: bool,
    system_reminder: Option<String>,
    auto_retry: bool,
    retry_attempts: u8,
    jarvis_voice: bool,
) -> Result<u64> {
    if let Err(error) = app.prepare_local_tools(remote).await {
        crate::logging::info(&format!(
            "RECOVERY_SEND_FAILED session_id={:?} previous_request_id={:?} request_id=unassigned phase=prepare content_bytes={} images={} retry_attempts={}",
            app.remote_session_id,
            app.current_message_id,
            content.len(),
            images.len(),
            retry_attempts
        ));
        return Err(error);
    }
    // Reload delivery is idempotent on the server: an exact repeat of its
    // hidden reminder is acknowledged with Done without running the agent.
    // Delivery does not imply successful execution, though. A provider failure
    // (including a fallback route switch) must resume that accepted turn rather
    // than replay the original delivery token. Keep the instructions, but mark
    // this as an execution retry. Do this at the shared send boundary so both
    // fallback resends and same-route retries behave identically.
    const EXECUTION_RETRY_PREFIX: &str = "<system-reminder>Retry the interrupted execution of the previous turn. Continue from the current conversation and completed tool results without repeating completed work.</system-reminder>\n\n";
    let recovery = app.cloud_recovery_reminder();
    let system_reminder = match (system_reminder, recovery.as_ref()) {
        (Some(reminder), Some(recovery)) => Some(format!("{reminder}\n\n{recovery}")),
        (None, Some(recovery)) => Some(recovery.clone()),
        (reminder, None) => reminder,
    };
    // Classify the final wire reminder, including cloud recovery context. A
    // cloud-only continuation otherwise bypasses the execution-retry marker.
    let system_reminder = system_reminder.map(|reminder| {
        if retry_attempts > 0
            && is_system
            && content.trim().is_empty()
            && images.is_empty()
            && !reminder.starts_with(EXECUTION_RETRY_PREFIX)
        {
            format!("{EXECUTION_RETRY_PREFIX}{reminder}")
        } else {
            reminder
        }
    });
    let msg_id = remote
        .send_message_with_origin(
            content.clone(),
            images.clone(),
            system_reminder.clone(),
            app.active_skill.clone(),
            jarvis_voice,
        )
        .await;
    let msg_id = match msg_id {
        Ok(id) => id,
        Err(error) => {
            // Errors can contain wire data, so keep diagnostics metadata-only.
            crate::logging::info(&format!(
                "RECOVERY_SEND_FAILED session_id={:?} request_id=unassigned previous_request_id={:?} phase=write content_bytes={} images={} retry_attempts={}",
                app.remote_session_id,
                app.current_message_id,
                content.len(),
                images.len(),
                retry_attempts
            ));
            return Err(error);
        }
    };
    crate::logging::info(&format!(
        "RECOVERY_SEND_SUBMITTED session_id={:?} request_id={} content_bytes={} images={} retry_attempts={} is_system={}",
        app.remote_session_id,
        msg_id,
        content.len(),
        images.len(),
        retry_attempts,
        is_system
    ));
    if !is_system {
        app.publish_user_image_previews(&images);
    }
    if recovery.is_some() {
        app.cloud_recovery_context = None;
        app.cloud_recovery_auto_pending = false;
    }
    app.last_submitted_draft = app
        .last_submitted_draft
        .take()
        .filter(|(id, draft)| {
            *id == app.current_message_id
                && !is_system
                && draft.expanded == content
                && draft.images == images
        })
        .map(|(_, draft)| (Some(msg_id), draft));
    app.current_message_id = Some(msg_id);
    app.expire_local_resume_offer();
    app.deferred_stream_done_id = None;
    app.is_processing = true;
    app.status = ProcessingStatus::Sending;
    app.status_detail = None;
    app.processing_started = Some(Instant::now());
    if !is_system {
        app.start_visible_turn();
    } else if !content.is_empty() {
        app.visible_turn_started.get_or_insert_with(Instant::now);
    }
    app.last_stream_activity = Some(Instant::now());
    app.remote_resume_activity = None;
    app.reset_streaming_tps();
    // A rejection can precede the first serving event. Preserve a control
    // selection for failover, never the last response's observed identity.
    app.hosted_failover_source =
        if app.is_serverless_session() && !app.remote_serverless_account_confirmed {
            app.serving_account()
        } else {
            None
        };
    // New turn -> new API call: the next usage report must replace, not merge
    // into, the previous call's cache counters (issue #441). Newer servers
    // also emit KvCacheRequest per call, which re-arms this flag per call.
    app.mark_stream_usage_call_boundary();
    app.thought_line_inserted = false;
    app.thinking_prefix_emitted = false;
    app.thinking_buffer.clear();
    app.remote_turn_streamed_output = false;
    app.rate_limit_pending_message = Some(PendingRemoteMessage {
        jarvis_voice,
        content,
        images,
        is_system,
        system_reminder,
        auto_retry,
        retry_attempts,
        retry_at: None,
        overload_attempts: 0,
    });
    app.autoreview_after_current_turn = !is_system;
    app.autojudge_after_current_turn = !is_system;
    remote.reset_call_output_tokens_seen();
    Ok(msg_id)
}

pub(in crate::tui::app) fn restore_prepared_remote_input(
    app: &mut App,
    prepared: input::PreparedInput,
) {
    crate::logging::info(&format!(
        "RECOVERY_DRAFT_RESTORED session_id={:?} request_id={:?} content_bytes={} images={}",
        app.remote_session_id,
        app.current_message_id,
        prepared.raw_input.len(),
        prepared.images.len()
    ));
    app.input = prepared.raw_input;
    app.pending_images = prepared.images;
    app.input_image_markers = prepared.image_markers;
    app.pasted_contents = prepared.pasted_contents;
    app.ensure_input_image_markers();
    app.cursor_pos = app.input.len();
}

/// Restore a prepared prompt that was never delivered. An empty composer takes
/// it back exactly, keeping owned image markers and paste storage. A newer
/// draft is kept, and the prompt is recovered through the failover payload path.
pub(in crate::tui::app) fn restore_undelivered_prepared_input(
    app: &mut App,
    prepared: input::PreparedInput,
) {
    app.restore_complete_prepared_draft(prepared);
}

pub(in crate::tui::app) fn history_matches_pending_startup_prompt(app: &App) -> bool {
    if !app.submit_input_on_startup || !app.pending_images.is_empty() || app.input.trim().is_empty()
    {
        return false;
    }

    app.display_messages()
        .iter()
        .rev()
        .find(|message| message.role == "user")
        .is_some_and(|message| message.content == app.input)
}

/// Restore the visible user turn for a startup prompt that was sent before the
/// bootstrap History payload arrived. History replaces all display messages,
/// and the server does not emit a separate user-message event for this request.
pub(in crate::tui::app) fn restore_pending_startup_prompt_echo(app: &mut App) {
    let Some(prompt) = app.pending_startup_prompt_echo.take() else {
        return;
    };
    let already_visible = app
        .display_messages()
        .iter()
        .rev()
        .find(|message| message.role == "user")
        .is_some_and(|message| message.content == prompt);
    if !already_visible {
        app.push_display_message(DisplayMessage::user(prompt));
    }
}

pub(in crate::tui::app) async fn submit_prepared_remote_input(
    app: &mut App,
    remote: &mut RemoteConnection,
    prepared: input::PreparedInput,
) -> Result<()> {
    if app.rewind_ui.restore_request.is_some() || app.rewind_ui.replaced_session.is_some() {
        restore_prepared_remote_input(app, prepared);
        app.set_status_notice("Wait for the restored conversation");
        return Ok(());
    }
    if app.remote_model_switch_in_flight || app.auth_catalog_refresh_pending {
        crate::logging::info(&format!(
            "RECOVERY_SUBMISSION_DEFERRED session_id={:?} request_id={:?} reason=model_setup content_bytes={} images={} replacing_pending={}",
            app.remote_session_id,
            app.current_message_id,
            prepared.expanded.len(),
            prepared.images.len(),
            app.pending_prompt_after_model_switch.is_some()
        ));
        app.pending_prompt_after_model_switch = Some(prepared);
        app.set_status_notice(if app.auth_catalog_refresh_pending {
            "Prompt queued until model setup completes"
        } else {
            "Prompt queued until model switch completes"
        });
        return Ok(());
    }

    // Submitting before the bootstrap History payload has been applied is racy:
    // the session-change branch of the History handler calls
    // `clear_display_messages()`, which wipes the user message we are about to
    // echo locally (the prompt appears to "vanish" while the server still
    // streams a reply against it). Hold the prompt and let
    // `process_remote_followups` dispatch it once history is loaded - the same
    // gating that startup auto-submit already relies on.
    if !remote.has_loaded_history() {
        crate::logging::info(&format!(
            "RECOVERY_SUBMISSION_DEFERRED session_id={:?} request_id={:?} reason=history content_bytes={} images={} replacing_pending={}",
            app.remote_session_id,
            app.current_message_id,
            prepared.expanded.len(),
            prepared.images.len(),
            app.pending_prompt_before_history.is_some()
        ));
        app.pending_prompt_before_history = Some(prepared);
        app.set_status_notice("Loading session...");
        return Ok(());
    }

    // Enter can run outside the follow-up loop while an older hosted daemon
    // still rejects messages. Keep its already-staged prompt and any newer
    // composer separate rather than silently replacing one with the other.
    if app.remote_server_has_update == Some(true)
        && let Some(delay) = hosted_reload_delay(app, remote)
    {
        app.remote_queue_retry_not_before = Some(Instant::now() + delay);
        if app.pending_prompt_before_history.is_some() || app.has_queued_followups() {
            restore_prepared_remote_input(app, prepared);
            app.set_status_notice("Server is reloading. Kept the new message as a draft");
        } else {
            app.pending_prompt_before_history = Some(prepared);
            app.set_status_notice("Prompt queued until server reload finishes");
        }
        return Ok(());
    }

    if let Some(command) =
        input::extract_input_shell_command(prepared.routing_input()).map(str::to_string)
    {
        submit_remote_input_shell(app, remote, prepared.raw_input, command).await?;
        return Ok(());
    }

    app.commit_pending_streaming_assistant_message();
    // This typed turn supersedes any voice reply that is still being prepared.
    if crate::tui::jarvis::always_on() {
        app.cancel_jarvis_speech();
    }
    // The user chose to continue differently, superseding any post-error fallback.
    app.clear_pending_fallback_offer();
    // Remember the typed prompt so we can restore it to the input box if this turn
    // fails (e.g. "token refresh needed"), instead of dropping it.
    app.last_submitted_input = Some(prepared.raw_input.clone());
    app.automatic_failover_targets.clear();
    app.automatic_failover_stopped = false;
    let echo_index = app.display_messages().len();
    app.push_display_message(DisplayMessage::user(prepared.raw_input.clone()));
    // Keyboard dispatch propagates Err to the TUI event loop. A failed write
    // is recoverable: keep the consumed composer (including attachments) and
    // report it here rather than exiting the client or claiming delivery.
    match app
        .begin_remote_send(
            remote,
            prepared.expanded.clone(),
            prepared.images.clone(),
            false,
        )
        .await
    {
        Ok(id) => app.last_submitted_draft = Some((Some(id), prepared)),
        Err(error) => {
            crate::logging::info(&format!(
                "RECOVERY_SUBMISSION_RESTORED session_id={:?} request_id={:?} content_bytes={} images={} queued={}",
                app.remote_session_id,
                app.current_message_id,
                prepared.expanded.len(),
                prepared.images.len(),
                app.queued_messages.len()
            ));
            app.remove_display_message(echo_index);
            restore_undelivered_prepared_input(app, prepared);
            app.push_display_message(DisplayMessage::error(format!(
                "Failed to send message: {error}"
            )));
            app.set_status_notice("Message not sent; draft restored");
            return Ok(());
        }
    }
    Ok(())
}

pub(super) async fn submit_remote_input_shell(
    app: &mut App,
    remote: &mut RemoteConnection,
    raw_input: String,
    command: String,
) -> Result<()> {
    app.commit_pending_streaming_assistant_message();
    app.push_display_message(DisplayMessage::user(raw_input));

    if command.trim().is_empty() {
        app.push_display_message(DisplayMessage::system(
            "Shell command cannot be empty after !.",
        ));
        app.set_status_notice("Shell command is empty");
        return Ok(());
    }

    let request_id = remote.send_input_shell(command.clone()).await?;
    app.note_client_action(crate::serverless::gateway::client_view::Action::Shell);
    app.current_message_id = Some(request_id);
    app.is_processing = true;
    app.status = ProcessingStatus::Sending;
    app.status_detail = None;
    app.processing_started = Some(Instant::now());
    app.start_visible_turn();
    app.last_stream_activity = Some(Instant::now());
    app.remote_resume_activity = None;
    app.reset_streaming_tps();
    app.thought_line_inserted = false;
    app.thinking_prefix_emitted = false;
    app.thinking_buffer.clear();
    app.rate_limit_pending_message = None;
    remote.reset_call_output_tokens_seen();
    app.set_status_notice(format!(
        "Running remote shell: {}",
        crate::util::truncate_str(&command, 48)
    ));
    Ok(())
}

/// Stage a submitted turn for the remote tick loop when the app is attached to
/// a remote session, returning true when it took ownership of the turn.
///
/// Only the LOCAL run loop consumes `App::pending_turn`. Any path that reaches
/// `App::submit_input` while remote (a slash command that turned out not to be
/// one, an unknown skill fallback, a staged prompt) would otherwise set a flag
/// nobody dispatches, freezing the client in "Sending" forever. Queueing hands
/// the turn to `process_remote_followups`, which also echoes the user message.
pub(in crate::tui::app) fn stage_turn_for_remote_tick_loop(app: &mut App, input: &str) -> bool {
    if !app.is_remote {
        return false;
    }
    let images = app.take_pending_image_payloads();
    if app.is_processing && !app.queue_mode {
        input::stage_local_interleave(app, input.to_string(), images);
        return true;
    }
    // Keep attachments with the queued turn, as input::stage_queued_input does.
    app.queued_messages.push(input.to_string());
    app.queued_message_images.extend(images);
    true
}

#[cfg(test)]
mod ssh_slash_tests;
pub(super) fn key_scroll_delta(key: &KeyEvent) -> Option<i32> {
    match key.code {
        KeyCode::Up => Some(-1),
        KeyCode::PageUp => Some(-10),
        KeyCode::Down => Some(1),
        KeyCode::PageDown => Some(10),
        _ => None,
    }
}

mod split;
mod transcript;
pub(in crate::tui::app) use super::key_handling::submit_remote_slash_input;
pub(in crate::tui::app) use split::{
    begin_remote_split_launch, finish_remote_split_launch,
    route_prepared_input_to_new_remote_session,
};
pub(in crate::tui::app) use transcript::{
    apply_remote_transcript_event, apply_transcript_event, submit_remote_voice_transcript,
    submit_voice_transcript,
};

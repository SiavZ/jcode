// Purpose: Submit prepared prompts and shell requests and keep them when the session is not ready.
// Invariants: Restore the draft with its images if a write fails. Defer prompts until history loads.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/input_dispatch.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/util.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/input/reasoning_region.rs
// ├── crates/jcode-tui/src/tui/app/input_images.rs
// ├── crates/jcode-tui/src/tui/app/jarvis.rs
// ├── crates/jcode-tui/src/tui/app/misc_ui/throughput.rs
// ├── crates/jcode-tui/src/tui/app/pending_actions.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch/restore.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch/send.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch/split.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch/ssh_slash_tests.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch/transcript.rs
// ├── crates/jcode-tui/src/tui/app/retry_policy.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/jarvis.rs
// └── external: crossterm [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/remote/input_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/jarvis_listen/dispatch/send.rs
// ├── crates/jcode-tui/src/tui/app/remote.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch/split.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch/transcript.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/enter.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/enter/slash_input.rs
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

/// Submit a prompt a person just entered; it lifts a lost tool approval.
pub(in crate::tui::app) async fn submit_typed_remote_input(
    app: &mut App,
    remote: &mut RemoteConnection,
    prepared: input::PreparedInput,
) -> Result<()> {
    input::note_typed_prompt(app, &prepared.expanded);
    submit_prepared_remote_input(app, remote, prepared).await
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
        if app.pending_prompt_after_model_switch.is_some() {
            restore_undelivered_prepared_input(app, prepared);
            app.set_status_notice("A prompt is already queued. Kept the new message as a draft");
            return Ok(());
        }
        crate::logging::info(&format!(
            "RECOVERY_SUBMISSION_DEFERRED session_id={:?} request_id={:?} reason=model_setup content_bytes={} images={}",
            app.remote_session_id,
            app.current_message_id,
            prepared.expanded.len(),
            prepared.images.len()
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
        if app.pending_prompt_before_history.is_some() {
            restore_undelivered_prepared_input(app, prepared);
            app.set_status_notice("Loading session. Kept the new message as a draft");
            return Ok(());
        }
        crate::logging::info(&format!(
            "RECOVERY_SUBMISSION_DEFERRED session_id={:?} request_id={:?} reason=history content_bytes={} images={}",
            app.remote_session_id,
            app.current_message_id,
            prepared.expanded.len(),
            prepared.images.len()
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
        submit_prepared_remote_shell(app, remote, prepared, command).await;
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

/// Run a composer shell command. Returns false when it could not be sent and
/// its draft is back in the composer.
pub(super) async fn submit_prepared_remote_shell(
    app: &mut App,
    remote: &mut RemoteConnection,
    prepared: input::PreparedInput,
    command: String,
) -> bool {
    let sent = submit_remote_input_shell(app, remote, prepared.raw_input.clone(), command).await;
    let Err(error) = sent else {
        return true;
    };
    // The echo is the last message: nothing is added between it and the write.
    let echo_index = app.display_messages().len().saturating_sub(1);
    app.remove_display_message(echo_index);
    restore_undelivered_prepared_input(app, prepared);
    app.push_display_message(DisplayMessage::error(format!(
        "Failed to send shell command: {error}"
    )));
    app.set_status_notice("Command not sent. Draft restored.");
    false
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

mod restore;
mod send;
mod split;
mod transcript;
pub(in crate::tui::app) use super::key_handling::submit_remote_slash_input;
pub(in crate::tui::app) use restore::{
    history_matches_pending_startup_prompt, restore_pending_startup_prompt_echo,
    restore_prepared_remote_input, restore_undelivered_prepared_input,
};
pub(in crate::tui::app) use send::{begin_remote_send, begin_remote_send_with_origin};
pub(in crate::tui::app) use split::{
    begin_remote_split_launch, finish_remote_split_launch,
    route_prepared_input_to_new_remote_session,
};
pub(in crate::tui::app) use transcript::{
    apply_remote_transcript_event, apply_transcript_event, submit_remote_voice_transcript,
    submit_voice_transcript,
};

// Purpose: Write one message to the daemon and record it as the current turn with its retry payload.
// Invariants: Prepare local tools before the write. Mark automatic retries as execution retries.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/input_dispatch/send.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud/handoff.rs
// ├── crates/jcode-tui/src/tui/app/jarvis.rs
// ├── crates/jcode-tui/src/tui/app/misc_ui/throughput.rs
// ├── crates/jcode-tui/src/tui/app/pending_actions.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/serverless_recovery.rs
// ├── crates/jcode-tui/src/tui/app/session_usage/open_call.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_display_stats.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// └── crates/jcode-tui/src/tui/backend.rs
use super::*;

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
    let typed = if retry_attempts > 0 {
        Some(false)
    } else {
        app.typed_prompts.contains(&content).then_some(true)
    };
    let msg_id = remote
        .send_message_with_origin(
            content.clone(),
            images.clone(),
            system_reminder.clone(),
            app.active_skill.clone(),
            jarvis_voice,
            typed,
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
    app.typed_prompts.retain(|prompt| *prompt != content);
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

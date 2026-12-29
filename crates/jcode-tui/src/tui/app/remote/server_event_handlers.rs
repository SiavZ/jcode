// Purpose: Apply tool completions, generated images, disconnects and explicit compact or resume results.
// Invariants: Flush streamed output before resetting the turn and preserve recoverable queued work across disconnection.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/server_event_handlers.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/cloud_environment.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/dialog_actions.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/catalog_refresh.rs
// ├── crates/jcode-tui/src/tui/app/input/reasoning_region.rs
// ├── crates/jcode-tui/src/tui/app/input/streaming.rs
// ├── crates/jcode-tui/src/tui/app/misc_ui/throughput.rs
// ├── crates/jcode-tui/src/tui/app/model_context_recovery_log.rs
// ├── crates/jcode-tui/src/tui/app/observe.rs
// ├── crates/jcode-tui/src/tui/app/remote.rs
// ├── crates/jcode-tui/src/tui/app/remote/queue_recovery/continuation.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect.rs
// ├── crates/jcode-tui/src/tui/app/remote/retry.rs
// ├── crates/jcode-tui/src/tui/app/retry_policy.rs
// ├── crates/jcode-tui/src/tui/app/rewind.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/subscribe_nudge.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/mermaid.rs
// ├── crates/jcode-tui/src/tui/stream_buffer.rs
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/remote/server_event_handlers.rs
// ├── crates/jcode-tui/src/tui/app/remote.rs
// ├── crates/jcode-tui/src/tui/app/remote/dispatch.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/actions.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/stream.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests/client_reload_safety.rs
// ├── crates/jcode-tui/src/tui/app/tests/attachment_redirect/redirect_recovery.rs
// ├── crates/jcode-tui/src/tui/app/tests/held_retry_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_02/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_02/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_05.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_failover_routes/route_confirmation.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_boundaries.rs
// ├── crates/jcode-tui/src/tui/app/tests/serverless_local_resume.rs
// └── crates/jcode-tui/src/tui/app/tests/serverless_local_resume/rejections.rs
use super::*;

pub(super) fn handle_todos(
    app: &mut App,
    remote: &impl RemoteEventState,
    session_id: String,
    payload: String,
    pushes: bool,
) -> bool {
    // A resume pushes the current snapshot before History. Even a byte-identical
    // answer on reconnect satisfies the first poll, but a stale session cannot.
    let expected = app
        .active_client_session_id()
        .or(app.resume_session_id.as_deref());
    if expected != Some(session_id.as_str()) {
        return false;
    }
    app.remote_todos_pushed = pushes;
    if pushes && !remote.has_loaded_history() {
        app.remote_todos_requested_at = Some(Instant::now());
    }
    app.receive_remote_todos(session_id, payload)
}

pub(super) fn handle_tool_done(
    app: &mut App,
    remote: &mut impl RemoteEventState,
    id: String,
    name: String,
    output: String,
    error: Option<String>,
) -> bool {
    use jcode_tui_tool_display::tool_receipt;

    let observed_duration = remote.take_tool_duration(&id);
    let duration_secs = DisplayMessage::tool_duration_from_output(&output)
        .or_else(|| {
            error
                .as_deref()
                .and_then(DisplayMessage::tool_duration_from_output)
        })
        .or(observed_duration);
    // The output can include completed batch siblings that the shorter error
    // omits. Use the error only if there's no body after the timing header.
    let failed = error.is_some();
    let output = match error {
        Some(reason) if tool_receipt(&name, &output).is_empty() => reason,
        _ => output,
    };
    let display_output = if failed {
        // A local edit diff is not evidence of what a failed remote tool did.
        remote.discard_tool(&id);
        let receipt = tool_receipt(&name, &output);
        if receipt.is_empty() {
            "Error: No diagnostic captured".to_string()
        } else if let Some(reason) = receipt.strip_prefix("error:") {
            // A lowercase diagnostic alone can be quoted data from a read.
            format!("Error:{reason}")
        } else if ["Error:", "Failed:", "[Error]"]
            .iter()
            .any(|prefix| receipt.starts_with(prefix))
        {
            output.clone()
        } else {
            format!("Error: {output}")
        }
    } else {
        remote.handle_tool_done(&id, &name, &output)
    };
    let existing_tool_call = app
        .streaming_tool_calls
        .iter()
        .find(|tc| tc.id == id)
        .cloned();
    let tool_call = existing_tool_call.unwrap_or_else(|| ToolCall {
        id: id.clone(),
        name: name.clone(),
        input: serde_json::Value::Null,
        intent: None,
        thought_signature: None,
    });
    app.commit_pending_streaming_assistant_message();
    crate::tui::mermaid::clear_streaming_preview_diagram();
    let is_batch = tool_call.name == "batch";
    app.observe_tool_result(&tool_call, &output, failed, None);
    app.note_tool_completed(&tool_call, failed);
    app.note_tool_completed_for_subscribe_nudge(&tool_call, duration_secs, &output, failed);
    app.push_display_message(DisplayMessage {
        role: "tool".to_string(),
        content: display_output,
        tool_calls: vec![],
        duration_secs,
        title: None,
        tool_data: Some(tool_call.clone()),
    });
    app.note_todo_gate_result(&tool_call, &output, failed);
    if is_batch {
        app.batch_progress = None;
    }
    // Only remove the completed call. When the model emits several tool calls
    // in one assistant message, siblings that already streamed their parsed
    // input/intent are still waiting for their own ToolDone; clearing the
    // whole list here made their rows render with no intent or summary.
    app.streaming_tool_calls.retain(|tc| tc.id != id);
    app.stream_message_ended = false;
    app.status = ProcessingStatus::Streaming;
    true
}

pub(super) fn handle_generated_image(
    app: &mut App,
    id: String,
    path: String,
    metadata_path: Option<String>,
    output_format: String,
    revised_prompt: Option<String>,
) -> bool {
    app.pause_streaming_tps(false);
    app.commit_pending_streaming_assistant_message();
    let input = crate::message::generated_image_tool_input(
        &path,
        metadata_path.as_deref(),
        &output_format,
        revised_prompt.as_deref(),
    );
    let tool_call = ToolCall {
        id: id.clone(),
        name: crate::message::GENERATED_IMAGE_TOOL_NAME.to_string(),
        input,
        intent: Some("OpenAI native image generation".to_string()),
        thought_signature: None,
    };
    let summary = crate::message::generated_image_summary(
        &path,
        metadata_path.as_deref(),
        &output_format,
        revised_prompt.as_deref(),
    );
    app.push_display_message(DisplayMessage {
        role: "tool".to_string(),
        content: summary,
        tool_calls: vec![],
        duration_secs: None,
        title: Some("Generated image".to_string()),
        tool_data: Some(tool_call),
    });
    app.status = ProcessingStatus::Streaming;
    true
}

pub(in super::super) fn handle_disconnect(
    app: &mut App,
    state: &mut RemoteRunState,
    reason: Option<RemoteDisconnectReason>,
) {
    app.local_resume_disconnected();
    app.pending_account_switch_target = None;
    app.invalidate_rewind_ui();
    app.close_ask_user_dialogs_on_disconnect();
    // The daemon may have applied the switch, but the acknowledgement was
    // lost. Never wait on an old connection's request ID or blindly resend.
    if app.pending_automatic_failover_request_id.is_some() {
        fail_pending_automatic_failover(app, "Connection lost before route confirmation");
    } else if app.remote_model_switch_in_flight {
        app.log_recovery_event(
            crate::logging::LogLevel::Warn,
            "RECOVERY_MODEL_SWITCH_STOPPED",
            "disconnected_before_confirmation",
        );
        // Manual switches have no automatic-failover request ID. Their
        // acknowledgement is just as connection-scoped: keeping this flag
        // would park every later prompt forever after reconnect. Do not send
        // a prompt intended for a route whose switch was never confirmed.
        app.remote_model_switch_in_flight = false;
        restore_unconfirmed_model_switch_prompts(app);
        app.push_display_message(DisplayMessage::error(
            "Connection lost before model switch confirmation. Any waiting prompt was restored instead of sent on an unconfirmed route. Check /model after reconnecting.".to_string(),
        ));
        app.set_status_notice("Model switch unconfirmed; check /model");
    }
    app.revoke_cloud_environment();
    let detail = if state.server_reload_in_progress {
        "server reload in progress".to_string()
    } else if let Some(reason) = reason.as_ref() {
        format_disconnect_reason(reason)
    } else {
        "connection to server dropped".to_string()
    };
    crate::logging::warn(&format!(
        "handle_disconnect: session={:?}, remote_session_id={:?}, reason={:?}, detail={}",
        app.resume_session_id, app.remote_session_id, reason, detail
    ));
    // A disconnect can drop the final auth catalog completion event. Keep any
    // queued prompt for reconnect, but release the transient model-setup gate so
    // it cannot remain blocked forever waiting for an event that was lost.
    app.finish_auth_catalog_refresh();
    // The cancel answer cannot arrive on a dead connection. Ask again later.
    app.soft_interrupt_recovery = None;
    state.last_disconnect_reason = Some(detail.clone());

    let uncertain = app.stop_uncertain_claude_resend();
    let scheduled_retry =
        !uncertain && app.schedule_pending_remote_retry(&format!("⚡ Connection lost ({detail})."));
    if !scheduled_retry && !uncertain {
        // A queued follow-up that was already dispatched (dequeued into an
        // in-flight send) has no auto-retry path. Dropping it here would lose
        // the user's queued message when a reload/disconnect races the
        // turn-end dispatch (issue #391); put it back on the queue instead so
        // it is re-sent once the turn is proven idle after reconnect.
        if !recover_undelivered_queued_continuation(app, "disconnect") {
            app.clear_pending_remote_retry();
        }
    }
    let recovered_local = recover_local_interleave_to_queue(app, "disconnect");
    app.current_message_id = None;
    app.last_stream_activity = None;
    app.remote_resume_activity = None;
    let ops = app.stream_buffer.flush();
    app.apply_stream_ops(ops);
    if !app.streaming.streaming_text.is_empty() {
        let content = app.take_streaming_text();
        let content = app.collapse_reasoning_for_commit(content);
        if !content.trim().is_empty() {
            app.push_display_message(DisplayMessage {
                role: "assistant".to_string(),
                content,
                tool_calls: vec![],
                duration_secs: None,
                title: None,
                tool_data: None,
            });
        }
    }
    app.clear_streaming_render_state();
    app.streaming_tool_calls.clear();
    app.batch_progress = None;
    app.thought_line_inserted = false;
    app.thinking_prefix_emitted = false;
    app.thinking_buffer.clear();
    if recovered_local || !app.pending_soft_interrupts.is_empty() {
        crate::logging::info(&format!(
            "Preserving {} pending soft interrupt(s) across disconnect",
            app.pending_soft_interrupts.len()
        ));
    }
    app.reset_streaming_tps();
    app.is_processing = false;
    app.status = ProcessingStatus::Idle;
    app.stream_message_ended = false;
    app.clear_visible_turn_started();
    app.disconnect_todo_workers();
    state.disconnect_start = Some(Instant::now());
    state.reconnect_attempts = state.reconnect_attempts.max(1);
    state.reload_recovery_attempted = false;
    app.push_display_message(DisplayMessage {
        role: "system".to_string(),
        content: reconnect_status_message(app, state, &detail),
        tool_calls: Vec::new(),
        duration_secs: None,
        title: Some(CONNECTION_MESSAGE_TITLE.to_string()),
        tool_data: None,
    });
    state.disconnect_msg_idx = Some(app.display_messages.len() - 1);
    state.reconnect_attempts = 1;
}

pub(super) fn handle_compact_result(app: &mut App, message: String, success: bool) -> bool {
    app.push_display_message(DisplayMessage::system(message));
    if success {
        app.set_status_notice("Compacting context");
    } else {
        app.set_status_notice("Compaction failed");
    }
    false
}

pub(super) fn handle_resume_all_result(app: &mut App, resumed: usize, message: String) -> bool {
    app.push_display_message(DisplayMessage::system(message));
    if resumed == 0 {
        app.set_status_notice("No sessions to resume");
    } else if resumed == 1 {
        app.set_status_notice("Resuming 1 session");
    } else {
        app.set_status_notice(format!("Resuming {} sessions", resumed));
    }
    false
}

// Purpose: Validate scoped event envelopes and separate control responses before turn application.
// Invariants: Reject nested scopes and stale generations and defer completion until paced output has drained.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/server_events_event_dispatch.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/auth_claude_cli_control.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/model_context_failover_notices.rs
// ├── crates/jcode-tui/src/tui/app/remote/queue_recovery.rs
// ├── crates/jcode-tui/src/tui/app/remote/queue_recovery/continuation.rs
// ├── crates/jcode-tui/src/tui/app/remote/retry.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/control_replies.rs
// ├── crates/jcode-tui/src/tui/app/remote/turn_identity.rs
// ├── crates/jcode-tui/src/tui/app/retry_policy.rs
// ├── crates/jcode-tui/src/tui/app/rewind.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_storage_recovery.rs
// ├── crates/jcode-tui/src/tui/app/tasks_dialog_stop/replies.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// └── crates/jcode-tui/src/tui/jarvis.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/remote/server_events_event_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/remote/effort/tests.rs
// ├── crates/jcode-tui/src/tui/app/remote/kv_cache_miss_tests.rs
// ├── crates/jcode-tui/src/tui/app/remote/kv_cache_miss_tests/refresh_notices.rs
// ├── crates/jcode-tui/src/tui/app/remote/latency.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/runtime_command_tests.rs
// ├── crates/jcode-tui/src/tui/app/remote/turn_identity_tests.rs
// └── crates/jcode-tui/src/tui/app/remote/turn_identity_tests/rejections.rs
//! Remote turn-scoped event dispatch.

use super::*;

/// Presence, catalog and telemetry traffic must not defeat idle hibernation.
/// Other events may mutate the transcript or start active work.
pub(super) fn wake_reason(event: &ServerEvent) -> Option<&'static str> {
    match event {
        ServerEvent::Pong { .. }
        | ServerEvent::Ack { .. }
        | ServerEvent::SwarmStatus { .. }
        | ServerEvent::SidePanelState { .. }
        | ServerEvent::Todos { .. }
        | ServerEvent::AccountUsage { .. }
        | ServerEvent::ModelUsageUpdated { .. }
        | ServerEvent::AvailableModelsUpdated { .. }
        | ServerEvent::MemoryActivity { .. }
        | ServerEvent::McpReady { .. }
        | ServerEvent::McpStatus { .. } => None,
        ServerEvent::History { .. } => Some("server_history"),
        ServerEvent::SidePaneImages { .. } => Some("server_images"),
        ServerEvent::SwarmPlan { .. } => Some("server_swarm_plan"),
        ServerEvent::Notification { .. } => Some("server_notification"),
        ServerEvent::ModelChanged { .. } => Some("server_model_changed"),
        ServerEvent::AgentModelsChanged { .. } => Some("server_agent_models_changed"),
        _ => Some("server_event"),
    }
}

pub(super) fn observe_turn_stream(
    app: &mut App,
    event: &ServerEvent,
    remote: &mut impl RemoteEventState,
) {
    // A turn can start in this session without this client sending a message:
    // swarm wake delivery, background-task wakes, scheduled tasks, resume-all,
    // or another window attached to the same session. When live turn-stream
    // events arrive while this client thinks the session is idle, adopt the
    // turn so the status line/spinner reflect the in-progress work and the
    // terminal Done/Error event can settle it like a resumed remote turn.
    let externally_started_turn_event = app.current_message_id.is_none()
        && !app.is_processing
        && matches!(
            event,
            ServerEvent::TextDelta { .. }
                | ServerEvent::TextReplace { .. }
                | ServerEvent::TextSuffixReplace { .. }
                | ServerEvent::ReasoningDelta { .. }
                | ServerEvent::ReasoningDone { .. }
                | ServerEvent::ToolStart { .. }
                | ServerEvent::ToolInput { .. }
                | ServerEvent::ToolExec { .. }
                | ServerEvent::ToolDone { .. }
                | ServerEvent::BatchProgress { .. }
                | ServerEvent::ConnectionPhase { .. }
                | ServerEvent::StatusDetail { .. }
        );
    if app.restored_failed_input.is_some()
        && matches!(
            event,
            ServerEvent::TextDelta { .. }
                | ServerEvent::TextReplace { .. }
                | ServerEvent::TextSuffixReplace { .. }
                | ServerEvent::ReasoningDelta { .. }
                | ServerEvent::ToolStart { .. }
                | ServerEvent::ToolInput { .. }
                | ServerEvent::ToolExec { .. }
                | ServerEvent::ToolDone { .. }
                | ServerEvent::BatchProgress { .. }
        )
    {
        app.withdraw_restored_failed_input_on_resume();
    }
    if externally_started_turn_event {
        app.expire_local_resume_offer();
        // Legacy servers may start the next turn without TurnStarted or
        // KvCacheRequest. A reconnect to an open call is not a new request.
        if app.cost.remote_call.closed {
            app.reset_streaming_tps();
            app.mark_stream_usage_call_boundary();
            remote.reset_call_output_tokens_seen();
        }
        app.streaming.response_output.reset();
        crate::logging::info(
            "Adopting externally started turn: stream event received while idle with no current_message_id",
        );
        app.is_processing = true;
        if app.processing_started.is_none() {
            app.processing_started = Some(Instant::now());
        }
        app.last_stream_activity = Some(Instant::now());
    }
}

pub(in crate::tui::app) fn handle_server_event(
    app: &mut App,
    event: ServerEvent,
    remote: &mut impl RemoteEventState,
) -> bool {
    if app.handle_claude_cli_control_event(&event) || control_replies::handle(app, &event) {
        if let ServerEvent::RuntimeCommandResult { id, .. } | ServerEvent::Error { id, .. } = &event
        {
            remote.finish_runtime_command(*id);
        }
        return true;
    }
    if app.handle_task_stop_event(&event) {
        return true;
    }
    if let ServerEvent::Error { id, .. } = &event
        && app.prompt_history_scope.switch_request == Some(*id)
    {
        return handle_server_event_inner(app, event, remote, None);
    }
    // Local capability registration is control traffic, even when a turn is
    // active. Process its acknowledgment before the scoped-turn terminal fence.
    if let ServerEvent::Ack { id } = &event
        && let Some(jarvis) = remote.finish_local_tools_request(*id, true)
    {
        if jarvis && crate::tui::jarvis::enabled() {
            app.set_status_notice("Jarvis voice replies ready");
            return true;
        }
        return false;
    }
    if let ServerEvent::Error { id, message, .. } = &event
        && let Some(jarvis) = remote.finish_local_tools_request(*id, false)
    {
        // Do not spin on a rejected registration (e.g. another owner).
        if jarvis && crate::tui::jarvis::enabled() {
            app.disable_jarvis();
        }
        app.push_display_message(DisplayMessage::error(format!(
            "Local tool registration failed: {message}. Voice replies are not ready."
        )));
        return true;
    }
    // Route mutation errors are control responses, not failed conversation
    // turns. Handle them before the scoped-turn terminal fence.
    if let ServerEvent::Error { id, message, .. } = &event
        && app.pending_automatic_failover_request_id == Some(*id)
    {
        super::super::fail_pending_automatic_failover(app, message);
        return true;
    }
    if let ServerEvent::Error { id, message, .. } = &event
        && app.fail_soft_interrupt_recovery(*id, message)
    {
        return true;
    }
    // Only unscoped replies can settle runtime requests. Task stops have
    // their own handler above. A worker message already has a send notice.
    match &event {
        ServerEvent::Done { id } if remote.finish_runtime_command(*id) => return true,
        ServerEvent::Error { id, message, .. } if remote.finish_runtime_command(*id) => {
            app.push_display_message(DisplayMessage::error(message.clone()));
            return true;
        }
        _ => {}
    }
    let (event, identity, usage_recovery) = match event {
        ServerEvent::TurnState {
            session_id,
            runtime_generation,
            turn_id,
            latest_turn_id,
        } => {
            let before = app.remote_turn_fence.active.clone();
            let new_generation = app
                .remote_turn_fence
                .different_generation(&runtime_generation);
            let newer_turn = app.remote_turn_fence.newer_turn(latest_turn_id);
            if app.remote_turn_fence.bootstrap(
                session_id,
                runtime_generation,
                latest_turn_id,
                turn_id,
            ) {
                if new_generation || newer_turn {
                    app.expire_local_resume_offer();
                }
                // A turn started while disconnected: its endings must not
                // merge with the last turn's, as on `TurnStarted`.
                if app.remote_turn_fence.active.is_some() && app.remote_turn_fence.active != before
                {
                    app.streaming.response_output.reset();
                    app.reset_streaming_tps();
                    app.mark_stream_usage_call_boundary();
                    remote.reset_call_output_tokens_seen();
                }
                if !app
                    .deferred_stream_done_identity
                    .as_ref()
                    .is_some_and(|identity| app.remote_turn_fence.is_latest(identity))
                {
                    app.deferred_stream_done_id = None;
                    app.deferred_stream_done_identity = None;
                }
                if app.remote_turn_fence.active.is_none()
                    && app.current_message_id.is_none()
                    && app.deferred_stream_done_id.is_none()
                {
                    let changed = app.is_processing;
                    app.cost.settle_remote_call();
                    app.is_processing = false;
                    app.status = ProcessingStatus::Idle;
                    app.processing_started = None;
                    app.remote_resume_activity = None;
                    app.finish_local_resume_if_idle();
                    return changed;
                }
            }
            return false;
        }
        ServerEvent::TurnStarted { identity } => {
            let same_turn = app.remote_turn_fence.accepts(&identity);
            if !app.remote_turn_fence.start(&identity) {
                return false;
            }
            if !same_turn {
                app.expire_local_resume_offer();
                app.reset_streaming_tps();
                app.mark_stream_usage_call_boundary();
                remote.reset_call_output_tokens_seen();
                app.serving_route = None;
                app.upstream_provider = None;
                app.deferred_stream_done_id = None;
                app.deferred_stream_done_identity = None;
                // A new turn's endings must not merge with the last turn's.
                app.streaming.response_output.reset();
            }
            app.is_processing = true;
            app.processing_started.get_or_insert_with(Instant::now);
            app.last_stream_activity = Some(Instant::now());
            app.status = ProcessingStatus::Streaming;
            return true;
        }
        ServerEvent::TurnEvent {
            identity,
            event,
            usage_recovery,
        } => {
            let paced_replay = matches!(&*event, ServerEvent::Done { .. })
                && app.deferred_stream_done_identity.as_ref() == Some(&identity)
                && app.remote_turn_fence.is_latest(&identity);
            if !app.remote_turn_fence.accepts(&identity)
                && !paced_replay
                && !(matches!(&*event, ServerEvent::Interrupted)
                    && app.remote_turn_fence.is_latest(&identity))
            {
                return false;
            }
            // Nested scopes could otherwise bypass this one validation boundary.
            if matches!(
                &*event,
                ServerEvent::TurnState { .. }
                    | ServerEvent::TurnStarted { .. }
                    | ServerEvent::TurnEvent { .. }
            ) {
                return false;
            }
            (*event, Some(identity), usage_recovery)
        }
        event => (event, None, None),
    };
    // Turn-scoped aliases of a request id never acknowledge a checkpoint request.
    if identity.is_none() && app_mod::rewind::handle_checkpoint_event(app, &event, remote) {
        return true;
    }
    // The gateway confirms which credential actually served this inference.
    // Unlike a control reply, this must not release a queued prompt or consume
    // an account/model acknowledgement. Unscoped idle id=0 is a resume sync.
    if (identity.is_some() || (!app.remote_turn_fence.scoped() && app.is_processing))
        && let ServerEvent::ModelChanged {
            id: 0,
            model,
            provider_name: Some(provider),
            error: None,
            resolved_credential,
            provider_oauth_account_label,
            ..
        } = &event
        && provider == "serverless"
        && app.is_serverless_session()
        && app.remote_provider_model.as_ref() == Some(model)
    {
        return match resolved_credential {
            Some(credential) => app.confirm_remote_serverless_account(
                *credential,
                provider_oauth_account_label.as_deref(),
            ),
            None => {
                app.hosted_failover_source = None;
                app.clear_hosted_account()
            }
        };
    }
    if identity.is_none()
        && app.remote_turn_fence.scoped()
        && matches!(
            &event,
            ServerEvent::Interrupted
                | ServerEvent::TextDelta { .. }
                | ServerEvent::TextReplace { .. }
                | ServerEvent::TextSuffixReplace { .. }
                | ServerEvent::RetryRollback { .. }
                | ServerEvent::TokenUsage { .. }
                | ServerEvent::KvCacheRequest { .. }
                | ServerEvent::ReasoningDelta { .. }
                | ServerEvent::ReasoningDone { .. }
                | ServerEvent::ToolStart { .. }
                | ServerEvent::ToolInput { .. }
                | ServerEvent::ToolExec { .. }
                | ServerEvent::ToolDone { .. }
                | ServerEvent::BatchProgress { .. }
                | ServerEvent::ConnectionPhase { .. }
                | ServerEvent::StatusDetail { .. }
                | ServerEvent::UpstreamProvider { model: Some(_), .. }
        )
    {
        return false;
    }
    let terminal = matches!(&event, ServerEvent::Done { .. } | ServerEvent::Error { .. });
    // Legacy control errors still use Error. Let their request-owned handlers
    // run, but never let an unscoped terminal settle an identity-aware turn.
    if identity.is_none()
        && app.remote_turn_fence.scoped()
        && let ServerEvent::Done { id } | ServerEvent::Error { id, .. } = &event
    {
        if matches!(&event, ServerEvent::Error { .. })
            && app.pending_agent_model_request_id == Some(*id)
        {
            return handle_server_event_inner(app, event, remote, usage_recovery);
        }
        if app.current_message_id != Some(*id) {
            return false;
        }
        if app.remote_turn_fence.active.is_none() {
            // Validation/auth failures and synthetic control completions
            // occur before turn acceptance, so they have no turn scope.
            let rejected_id = *id;
            let redraw = handle_server_event_inner(app, event, remote, usage_recovery);
            if !app.is_processing && app.current_message_id == Some(rejected_id) {
                app.current_message_id = None;
            }
            app.finish_local_resume_if_idle();
            return redraw;
        }
        if let ServerEvent::Error { message, .. } = event {
            recover_rejected_submission(app, remote, message);
            return true;
        }
        return false;
    }
    // Capture the failed input's identity before Error restores the composer
    // and consumes the pending request. Control replies must not arm F2.
    let offer = match &event {
        ServerEvent::Error { id, message, .. }
            if app.current_message_id == Some(*id)
                || (identity.is_some() && app.current_message_id.is_none()) =>
        {
            app.local_resume_target(message).map(|target| {
                (
                    target,
                    app.input.is_empty() && app.pending_images.is_empty(),
                )
            })
        }
        _ => None,
    };
    let mut redraw = handle_server_event_inner(app, event, remote, usage_recovery);
    if let Some(identity) = identity
        && terminal
    {
        if app.deferred_stream_done_id.is_some() {
            app.deferred_stream_done_identity = Some(identity);
        } else {
            app.remote_turn_fence.complete(&identity);
            app.deferred_stream_done_identity = None;
        }
    }
    if let Some((offer, composer_was_empty)) = offer {
        redraw |= app.offer_local_resume(offer, composer_was_empty);
    }
    if terminal {
        app.finish_local_resume_if_idle();
    }
    redraw
}

fn recover_rejected_submission(app: &mut App, remote: &mut impl RemoteEventState, message: String) {
    let recovered = recover_rejected_queued_continuation(app);
    if !recovered {
        app.restore_failed_input_to_box();
    }
    app.clear_pending_remote_retry();
    app.current_message_id = None;
    remote.clear_pending();
    // The rejected request never acquired this running turn.
    // Preserve its stream, timing and identity-owned busy state.
    app.is_processing = true;
    if matches!(app.status, ProcessingStatus::Sending) {
        app.status = ProcessingStatus::Thinking(Instant::now());
    }
    app.remote_resume_activity = Some(RemoteResumeActivity {
        session_id: app.remote_session_id.as_deref().unwrap_or("").to_owned(),
        observed_at: Instant::now(),
        current_tool_name: None,
    });
    app.push_display_message(DisplayMessage::error(message));
}

// These gateway rejections require a different route or a later attempt, not
// another copy of the same prompt. Keep structured failover offers separate.
pub(super) fn hosted_route_rejection(message: &str) -> Option<&'static str> {
    let (_, failure) = message.split_once("turn failed (")?;
    let (_, detail) = failure.split_once("): turn execution or persistence failed: ")?;
    match detail.trim() {
        "None of the accounts enabled for automatic switching are available. Check /account for usage and reset times, or select an account with /model."
        | "no BYOK pool account currently available" => Some(
            "Jcode received your message, but no account in the automatic pool is available. Check /account for reset times or select another account with /model.",
        ),
        "selected serverless account is cooling down" => Some(
            "Jcode received your message, but this account is temporarily unavailable. Changing models on the same account won't clear the cooldown. Check /account or choose another account with /model.",
        ),
        "selected serverless account has exhausted its usage quota" => {
            Some(App::HOSTED_QUOTA_NOTICE)
        }
        detail
            if detail.starts_with("OpenAI API error 400 ")
                && detail.contains("not supported when using Codex with a ChatGPT account") =>
        {
            Some(
                "Jcode received your message, but this ChatGPT account cannot use the selected model. Choose a supported model with /model.",
            )
        }
        _ => None,
    }
}

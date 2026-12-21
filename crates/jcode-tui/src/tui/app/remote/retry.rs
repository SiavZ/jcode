// Purpose: Resend eligible held turns and unwind failed automatic route selections.
// Invariants: Respect retry deadlines and connectivity checks and restore unconfirmed prompts when a switch fails.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/retry.rs
// ├── crates/jcode-app-core/src/network_retry.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/input/followups.rs
// ├── crates/jcode-tui/src/tui/app/model_context.rs
// ├── crates/jcode-tui/src/tui/app/model_context_recovery_log.rs
// ├── crates/jcode-tui/src/tui/app/pending_actions.rs
// ├── crates/jcode-tui/src/tui/app/prepared_recovery.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_storage_recovery.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// └── crates/jcode-tui/src/tui/backend.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/remote/retry.rs
// ├── crates/jcode-tui/src/tui/app/remote.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_event_handlers.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/model_changed.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events_event_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/remote/tick.rs
// └── crates/jcode-tui/src/tui/app/remote/tick/idle.rs
use super::*;

/// Notice for a turn the user typed that was held after a transient failure
/// (provider overload) and is now sent again: say plainly that their message
/// is being resent, instead of the internal "Retrying continuation" wording.
pub(in crate::tui::app) fn held_user_turn_resend_notice(
    pending: &crate::tui::app::PendingRemoteMessage,
) -> Option<String> {
    let resends = u16::from(pending.overload_attempts) + u16::from(pending.retry_attempts);
    (pending.auto_retry && !pending.is_system && resends > 0)
        .then(|| format!("✓ Resending your message (attempt {})...", resends + 1))
}

pub(in crate::tui::app) async fn dispatch_due_remote_retry(
    app: &mut App,
    remote: &mut RemoteConnection,
) -> bool {
    // The remote loop probes on both hints and timeout, alongside input.
    if !app
        .rate_limit_reset
        .is_some_and(|deadline| Instant::now() >= deadline)
        || app.held_network_deadline().is_some()
    {
        return false;
    }
    let blocker = if !remote.has_loaded_history() {
        Some("history_not_loaded")
    } else if app.is_processing {
        Some("active_turn")
    } else if app.remote_model_switch_in_flight {
        Some("model_switch_unconfirmed")
    } else if !app.pending_account_requests.is_empty() {
        Some("account_switch_unconfirmed")
    } else if app.awaiting_remote_interrupt_ack() {
        Some("interrupt_ack_pending")
    } else {
        None
    };
    if let Some(reason) = blocker {
        crate::logging::event_rate_limited(
            crate::logging::LogLevel::Info,
            &format!("retry_blocked:{}:{reason}", app.session.id),
            Duration::from_secs(30),
            "RECOVERY_RETRY_BLOCKED",
            app.recovery_log_fields(reason),
        );
        return false;
    }
    if !app.restore_remote_replay_skill() {
        return true;
    }
    if let Some(reason) = app
        .rate_limit_pending_message
        .as_ref()
        .and_then(|pending| remote.video_send_error(&pending.images))
    {
        app.set_status_notice(reason);
        return false;
    }
    let reset_time = app.rate_limit_reset.take();
    let account_change_resend = app.account_change_resend_at.take() == reset_time;
    let Some(pending) = app.rate_limit_pending_message.clone() else {
        app.log_recovery_event(
            crate::logging::LogLevel::Warn,
            "RECOVERY_RETRY_DISARMED",
            "deadline_without_pending_turn",
        );
        return false;
    };
    // Connectivity holds are probed and released by held_network.rs from the
    // remote loop before this deadline can dispatch.
    // An account change already announced this resend; do not also claim the
    // old account's limit reset.
    if !account_change_resend {
        let status = held_user_turn_resend_notice(&pending).unwrap_or_else(|| {
            let status = if pending.auto_retry {
                "✓ Retrying continuation..."
            } else {
                "✓ Rate limit reset. Retrying..."
            };
            let suffix = if pending.is_system {
                " (system message)"
            } else {
                ""
            };
            format!("{status}{suffix}")
        });
        app.push_display_message(DisplayMessage::system(status));
    }
    app.log_recovery_event(
        crate::logging::LogLevel::Info,
        "RECOVERY_RETRY_DISPATCH",
        "deadline_elapsed",
    );
    let overload_attempts = pending.overload_attempts;
    let sent = begin_remote_send_with_origin(
        app,
        remote,
        pending.content,
        pending.images,
        pending.is_system,
        pending.system_reminder,
        pending.auto_retry,
        pending.retry_attempts,
        pending.jarvis_voice,
    )
    .await;
    // The overload budget belongs to this turn: carry it across the resend so
    // it stops after OVERLOAD_RETRY_MAX_ATTEMPTS resends.
    if let Some(resent) = app.rate_limit_pending_message.as_mut() {
        resent.overload_attempts = overload_attempts;
    }
    if let Err(error) = sent {
        app.log_recovery_event(
            crate::logging::LogLevel::Warn,
            "RECOVERY_RETRY_SEND_FAILED",
            "transport_write_failed",
        );
        // User turns held by a rate limit were explicitly scheduled for retry
        // even if their initial send was not auto-retry.
        if let Some(pending) = app.rate_limit_pending_message.as_mut() {
            pending.auto_retry = true;
        }
        let reason = format!("Failed to resend held turn: {error}");
        if !app.schedule_pending_remote_retry(&reason) {
            app.pause_exhausted_auto_resume(
                format!(
                    "{reason}. Automatic retry limit reached. Reconnect and resend your message."
                ),
                "Retry send failed",
            );
        }
    } else {
        app.log_recovery_event(
            crate::logging::LogLevel::Info,
            "RECOVERY_RETRY_SENT",
            "transport_write_succeeded",
        );
    }
    true
}

pub(super) fn restore_unconfirmed_model_switch_prompts(app: &mut App) {
    if let Some(payload) = app.pending_fallback_resend.take() {
        app.restore_failover_payload(payload);
    }
    if let Some(prepared) = app.pending_prompt_after_model_switch.take() {
        input_dispatch::restore_undelivered_prepared_input(app, prepared);
    }
}

pub(super) fn fail_pending_automatic_failover(app: &mut App, reason: &str) {
    app.log_recovery_event(
        crate::logging::LogLevel::Warn,
        "RECOVERY_FALLBACK_STOPPED",
        "route_confirmation_failed",
    );
    app.automatic_failover_stopped = true;
    app.pending_automatic_failover_request_id = None;
    app.pending_automatic_failover_started = None;
    app.pending_automatic_failover_route = None;
    app.remote_model_switch_in_flight = false;
    restore_unconfirmed_model_switch_prompts(app);
    app.push_display_message(DisplayMessage::error(format!(
        "Fallback switch stopped: {}",
        App::compact_provider_failure(reason)
    )));
    app.set_status_notice("Fallback switch stopped; resend manually");
}

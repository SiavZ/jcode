// Purpose: Commit the reconnect handoff and reconcile saved recovery context with resumed turn state.
// Invariants: Fall back to the validated peek on load failure and retain elapsed time while clearing stale processing state.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/reconnect_helpers_01.rs
// ├── crates/jcode-app-core/src/tool/selfdev/mod.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// └── crates/jcode-tui/src/tui/app/turn_fields.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/remote/reconnect_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect/attach.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect_context_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/reload_recovery_replay/reload_delivery.rs
// └── crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/part_01.rs
use super::*;

pub(in crate::tui::app) fn finalize_reload_reconnect(
    app: &mut App,
    session_to_resume: Option<&str>,
    hints: ReloadReconnectHints,
    reconnected_after_disconnect: bool,
) {
    if session_to_resume.is_some_and(|id| app.handles_local_recovery(id)) {
        return;
    }
    let should_queue_reload_continuation = hints.reload_ctx_for_session.is_some();
    crate::logging::info(&format!(
        "Reload continuation check: should_queue={}, reload_info_empty={}, has_ctx={}, has_marker={}",
        should_queue_reload_continuation,
        app.reload_info.is_empty(),
        hints.reload_ctx_for_session.is_some(),
        hints.has_client_reload_marker
    ));
    if should_queue_reload_continuation {
        app.pending_reload_reconnect_status = None;
        // Another reconnect consumer can remove the context after our peek.
        // Keep that validated snapshot so recovery is not silently abandoned.
        let reload_ctx = session_to_resume
            .and_then(|sid| {
                let result = ReloadContext::load_for_session(sid);
                crate::logging::info(&format!(
                    "Reload load_for_session({}) = {:?}",
                    sid,
                    result.as_ref().map(|r| r.is_some())
                ));
                match result { Ok(context) => context, Err(error) => { crate::logging::warn(&format!("Reload context unavailable; retaining validated peek: {error}")); None } }
            })
            .or_else(|| {
                if hints.reload_ctx_for_session.is_some() {
                    crate::logging::info(&format!(
                        "RECOVERY_CONTEXT_FALLBACK source=tui_reconnect session_id={:?} request_id={:?} reason=load_unavailable fallback=peeked_context queued_count={}",
                        session_to_resume,
                        app.current_message_id,
                        app.hidden_queued_system_messages.len(),
                    ));
                }
                hints.reload_ctx_for_session
            });

        let background_task_note = session_to_resume.map_or_else(
            String::new,
            crate::tui::app::reload_persisted_background_tasks_note,
        );
        let directive = ReloadContext::recovery_directive(
            reload_ctx.as_ref(),
            false,
            &background_task_note,
            None,
        );

        if let Some(directive) = directive {
            let session_id = session_to_resume.unwrap_or("unknown");
            let queued = queue_reload_continuation_once(
                app,
                session_id,
                directive,
                "Reload complete - continuing because reload recovery was pending.",
            );
            if queued
                && app.current_message_id.is_none()
                && (app.remote_resume_activity.is_some() || app.is_processing)
            {
                crate::logging::info(&format!(
                    "RECOVERY_PROCESSING_RESET source=tui_reconnect session_id={:?} request_id={:?} reason=stale_resumed_processing queued_count={}",
                    session_id,
                    app.current_message_id,
                    app.hidden_queued_system_messages.len(),
                ));
                crate::logging::info(
                    "Reload reconnect: clearing stale resumed-processing state before dispatching continuation",
                );
                app.remote_resume_activity = None;
                app.is_processing = false;
                app.status = ProcessingStatus::Idle;
                // Reload recovery continues the same visible turn. Only the
                // request-level processing state is stale, not its elapsed time.
                app.visible_turn_started = app.visible_turn_started.or(app.processing_started);
                app.processing_started = None;
                app.last_stream_activity = None;
                app.replay_processing_started_ms = None;
                app.replay_elapsed_override = None;
            }

            ReloadContext::log_recovery_outcome(
                "tui_reconnect",
                session_id,
                if queued { "resumed" } else { "skipped" },
                if queued {
                    "queued initiator continuation after reconnect"
                } else {
                    "initiator continuation already scheduled"
                },
            );
        } else {
            ReloadContext::log_recovery_outcome(
                "tui_reconnect",
                session_to_resume.unwrap_or("unknown"),
                "failed",
                "reload context missing for reconnecting initiator session",
            );
            crate::logging::warn(
                "Reload context missing for initiating session after reconnect; skipping selfdev continuation",
            );
        }
        app.reload_info.clear();
    } else if hints.has_client_reload_marker {
        app.pending_reload_reconnect_status = None;
        ReloadContext::log_recovery_outcome(
            "tui_reconnect",
            session_to_resume.unwrap_or("unknown"),
            "skipped",
            "client reload marker present without session reload context",
        );
        if !reconnected_after_disconnect && !app.reload_info.is_empty() {
            app.push_display_message(DisplayMessage::system(app.reload_info.join("\n")));
        }
        app.push_display_message(DisplayMessage::system(
            "Reload complete - no continuation queued because no recovery context was pending."
                .to_string(),
        ));
        app.reload_info.clear();
    }
}

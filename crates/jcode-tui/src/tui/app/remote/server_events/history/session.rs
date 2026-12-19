// Purpose: Reset session-specific state, restore usage totals and adopt live activity during attachment.
// Invariants: Keep eligible startup sends and retries, clear prior session queues and respect the scoped turn fence.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/server_events/history/session.rs
// ├── crates/jcode-app-core/src/lib.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── crates/jcode-protocol/src/swarm_status.rs
// ├── crates/jcode-tui/src/tui/app/input/streaming.rs
// ├── crates/jcode-tui/src/tui/app/misc_ui.rs
// ├── crates/jcode-tui/src/tui/app/misc_ui/throughput.rs
// ├── crates/jcode-tui/src/tui/app/navigation/chat.rs
// ├── crates/jcode-tui/src/tui/app/remote/queue_recovery.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/session.rs
// ├── crates/jcode-tui/src/tui/app/remote/turn_identity.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_display_stats.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_clear.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_tasks.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/todos_view.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// └── crates/jcode-tui/src/tui/backend.rs
use super::*;

pub(super) fn enter(
    app: &mut App,
    remote: &mut impl RemoteEventState,
    session_id: &str,
    prev_session_id: Option<&str>,
) -> bool {
    crate::set_current_session(session_id);
    if app.client_focused() {
        app.note_client_focus(true);
    } else {
        app.note_client_session_only();
    }
    let session_changed = prev_session_id != Some(session_id);
    if session_changed {
        // Drop the previous session's snapshot and polling deadlines.
        // Otherwise attach can inherit a 1s local / 2s SSH todo delay.
        // A resume sends its authoritative todo snapshot before the
        // large History frame. Keep that snapshot, never the old one.
        if app
            .remote_todos_payload
            .as_ref()
            .is_some_and(|(id, _)| id != session_id)
        {
            app.remote_todos_payload = None;
        }
        app.remote_todos_requested_at = None;
        app.pinned_todos_checked_at = None;
        app.remote_available_service_tiers = None;
        app.usage_reset.openai_quota_rejected = false;
    }
    // Bootstrap History predates early sends and restored holds on this connection.
    let preserve_startup_send = prev_session_id.is_none()
        && !remote.has_loaded_history()
        && app.is_processing
        && app.current_message_id.is_some();

    let preserve_saved_retry = prev_session_id.is_none()
        && app.resume_session_id.as_deref() == Some(session_id)
        && app.last_submitted_draft.is_some();
    if session_changed {
        if !preserve_startup_send && !preserve_saved_retry {
            app.rate_limit_pending_message = None;
            app.last_submitted_draft = None;
        }
        if !preserve_saved_retry {
            app.rate_limit_reset = None;
        }
        app.connection_type = None;
        app.status_detail = None;
        app.clear_display_messages();
        app.clear_streaming_render_state();
        app.streaming_tool_calls.clear();
        app.thought_line_inserted = false;
        app.thinking_prefix_emitted = false;
        app.thinking_buffer.clear();
        reset_session_usage(app, remote);
        if !preserve_startup_send {
            app.processing_started = None;
            app.clear_visible_turn_started();
            app.last_stream_activity = None;
            app.is_processing = false;
            app.status = ProcessingStatus::Idle;
        }
        app.replay_processing_started_ms = None;
        app.replay_elapsed_override = None;
        app.reset_streaming_tps();
        app.stream_message_ended = false;
        app.remote_resume_activity = None;
        app.follow_chat_bottom();
        if prev_session_id.is_some() {
            app.queued_messages.clear();
            app.queued_message_images.clear();
            app.queued_commands.clear();
            app.interleave_message = None;
            app.interleave_images.clear();
            app.clear_pending_soft_interrupt_tracking();
            app.background_task_rows.clear();
        }
        app.remote_side_pane_images.clear();
        app.invalidate_side_pane_images_signature();
        app.remote_swarm_members.clear();
        app.swarm_plan_items.clear();
        app.swarm_plan_version = None;
        app.swarm_plan_swarm_id = None;
    }
    if session_changed {
        app.refresh_pinned_todos_now();
    }
    // A fresh client can learn its session id before the first History,
    // so an empty row list must still be seeded.
    // shortcut: this rescans the task dir on reattaches with no rows;
    // track "seeded for this attachment" if that scan gets slow.
    if session_changed || app.background_task_rows.is_empty() {
        app.seed_running_background_tasks(session_id);
    } else {
        // A reattach may have missed completions of the rows it shows.
        // shortcut: tasks started while away get no row until their
        // completion; seed them from the daemon if that matters.
        app.reconcile_running_background_tasks(session_id);
    }

    session_changed
}
pub(super) fn restore_usage(
    app: &mut App,
    session_id: &str,
    session_changed: bool,
    total_tokens: Option<(u64, u64)>,
    token_usage_totals: Option<crate::protocol::TokenUsageTotals>,
) {
    let history_total_tokens = total_tokens
        .or_else(|| token_usage_totals.map(|totals| (totals.input_tokens, totals.output_tokens)));
    if session_changed || history_total_tokens.is_some() {
        app.remote_total_tokens = history_total_tokens;
    }
    if session_changed || token_usage_totals.is_some() {
        app.remote_token_usage_totals = token_usage_totals;
    }
    if let Some(totals) = token_usage_totals {
        app.token_accounting.total_input_tokens = 0;
        app.token_accounting.total_output_tokens = 0;
        app.token_accounting.total_cache_reported_input_tokens = 0;
        app.token_accounting.total_cache_prompt_tokens = 0;
        app.token_accounting.total_cache_read_tokens = 0;
        app.token_accounting.total_cache_creation_tokens = 0;
        app.token_accounting.total_cache_optimal_input_tokens = 0;
        app.token_accounting.total_cache_optimal_read_tokens = 0;
        // Restart the yield window: a baseline from before the refresh
        // must not become the denominator of the next request.
        app.token_accounting.cache_next_optimal_input_tokens = None;
        app.token_accounting.last_cache_optimal_input_tokens = None;
        app.token_accounting.current_request_has_optimal = false;
        // Token totals are restored from history above, but the dollar
        // cost was never reconstructed, so resumed sessions showed `$0`
        // in the cost widget until a new call happened. Price the
        // restored totals once to seed the displayed cost.
        app.seed_cost_from_history_totals(&totals);
    }
    if let Some(totals) = token_usage_totals {
        crate::logging::info(&format!(
            "Remote history token totals: session={} messages_with_usage={} input={} output={} cache_reported={} cache_read={} cache_write={}",
            session_id,
            totals.messages_with_token_usage,
            totals.input_tokens,
            totals.output_tokens,
            totals.cache_reported_input_tokens,
            totals.cache_read_input_tokens,
            totals.cache_creation_input_tokens
        ));
    }
}
pub(super) fn restore_activity(
    app: &mut App,
    session_id: &str,
    activity: Option<crate::protocol::SessionActivitySnapshot>,
) {
    let activity = if app.remote_turn_fence.scoped() {
        app.remote_turn_fence
            .active
            .as_ref()
            .map(|_| crate::protocol::SessionActivitySnapshot {
                is_processing: true,
                current_tool_name: activity
                    .as_ref()
                    .and_then(|activity| activity.current_tool_name.clone()),
            })
    } else {
        activity
    };
    if let Some(activity) = activity.filter(|activity| activity.is_processing) {
        let current_tool_name = activity.current_tool_name.clone();
        app.is_processing = true;
        if app.processing_started.is_none() {
            app.processing_started = Some(Instant::now());
        }
        if app.last_stream_activity.is_none() {
            app.last_stream_activity = Some(Instant::now());
        }
        app.remote_resume_activity = Some(RemoteResumeActivity {
            session_id: session_id.to_string(),
            observed_at: Instant::now(),
            current_tool_name: current_tool_name.clone(),
        });
        app.status = match current_tool_name {
            Some(tool_name) => ProcessingStatus::RunningTool(tool_name),
            None => ProcessingStatus::Thinking(Instant::now()),
        };
    } else {
        app.remote_resume_activity = None;
    }
}

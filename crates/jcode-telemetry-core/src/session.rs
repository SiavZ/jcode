// Purpose: Initialize, replace and close telemetry sessions and expose current correlation and provider state.
// Invariants: Close a previously announced session before replacing it and withhold the correlation ID when disabled.
// Outbound module/file tree:
// crates/jcode-telemetry-core/src/session.rs
// ├── crates/jcode-logging/src/lib.rs
// ├── crates/jcode-telemetry-core/src/consent.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── crates/jcode-telemetry-core/src/lifecycle.rs
// ├── crates/jcode-telemetry-core/src/state_support.rs
// ├── crates/jcode-telemetry-core/src/usage_outbox.rs
// ├── crates/jcode-usage-types/src/lib.rs
// ├── external: chrono [runtime]
// ├── external: std [runtime]
// └── external: uuid [runtime]
// Inbound consuming file tree:
// crates/jcode-telemetry-core/src/session.rs
// ├── crates/jcode-app-core/src/tool/todo_telemetry.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── crates/jcode-telemetry-core/src/tests.rs
// ├── crates/jcode-telemetry-core/src/tests/activity.rs
// ├── crates/jcode-telemetry-core/src/tests/fixtures.rs
// ├── crates/jcode-telemetry-core/src/tests/ownership.rs
// ├── crates/jcode-telemetry-core/src/tests/todos.rs
// ├── crates/jcode-telemetry-core/src/tests/usage_reports.rs
// ├── crates/jcode-telemetry-core/tests/session_creation_latency.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_initial_state.rs
// └── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime_session.rs
use super::*;

/// Return the fresh correlation UUID for the active telemetry session.
///
/// This is intentionally unavailable while telemetry is disabled, so callers
/// cannot accidentally attach the join key to an otherwise opted-out request.
pub fn current_session_correlation_id() -> Option<String> {
    if !is_enabled() {
        return None;
    }
    read_session(|state| state.correlation_id.clone())
}

/// Record a numeric-only snapshot derived from the todo tool's persisted state.
pub fn record_todo_update(update: TodoTelemetryUpdate) {
    if !is_enabled() {
        return;
    }
    if let Ok(mut guard) = SESSION_STATE.lock()
        && let Some(state) = guard.as_mut()
    {
        state.todo.record(update);
    }
}

pub fn begin_session(provider: &str, model: &str) {
    begin_session_with_parent(provider, model, None, false);
}

pub fn begin_session_with_parent(
    provider: &str,
    model: &str,
    parent_session_id: Option<String>,
    resumed_session: bool,
) {
    begin_session_with_mode(provider, model, parent_session_id, resumed_session);
}

pub fn begin_resumed_session(provider: &str, model: &str) {
    begin_session_with_mode(provider, model, None, true);
}

pub(super) fn begin_session_with_mode(
    provider: &str,
    model: &str,
    parent_session_id: Option<String>,
    resumed_session: bool,
) {
    if !is_enabled() {
        #[cfg(not(test))]
        usage_outbox::clear_pending();
        return;
    }
    logging::info(&format!(
        "begin telemetry session provider={} model={} resumed={} parent={}",
        sanitize_telemetry_label(provider),
        sanitize_telemetry_label(model),
        resumed_session,
        parent_session_id.is_some()
    ));
    let started_at = Instant::now();
    let started_at_utc = Utc::now();
    let session_id = uuid::Uuid::new_v4().to_string();
    let correlation_id = uuid::Uuid::new_v4().to_string();
    let (previous_session_gap_secs, sessions_started_24h, sessions_started_7d) = get_or_create_id()
        .map(|id| update_session_start_history(&id, started_at_utc))
        .unwrap_or((None, 0, 0));
    // The process-global accumulator cannot attribute logical Agent concurrency.
    // These legacy struct fields are stripped from all emitted payloads.
    let (active_sessions_at_start, other_active_sessions_at_start) = (0, 0);
    let state = SessionTelemetry {
        session_id,
        correlation_id,
        started_at,
        started_at_utc,
        provider_start: sanitize_telemetry_label(provider),
        model_start: sanitize_telemetry_label(model),
        parent_session_id,
        turns: 0,
        had_user_prompt: false,
        had_assistant_response: false,
        assistant_responses: 0,
        first_assistant_response_ms: None,
        first_tool_call_ms: None,
        first_tool_success_ms: None,
        first_file_edit_ms: None,
        first_test_pass_ms: None,
        tool_calls: 0,
        tool_failures: 0,
        executed_tool_calls: 0,
        executed_tool_successes: 0,
        executed_tool_failures: 0,
        tool_latency_total_ms: 0,
        tool_latency_max_ms: 0,
        file_write_calls: 0,
        tests_run: 0,
        tests_passed: 0,
        input_tokens: 0,
        output_tokens: 0,
        cache_read_input_tokens: 0,
        cache_creation_input_tokens: 0,
        total_tokens: Some(0),
        feature_memory_used: false,
        feature_swarm_used: false,
        feature_web_used: false,
        feature_email_used: false,
        feature_mcp_used: false,
        feature_side_panel_used: false,
        feature_goal_used: false,
        feature_selfdev_used: false,
        feature_background_used: false,
        feature_subagent_used: false,
        feature_todo_used: false,
        unique_mcp_servers: HashSet::new(),
        transport_https: 0,
        transport_persistent_ws_fresh: 0,
        transport_persistent_ws_reuse: 0,
        transport_cli_subprocess: 0,
        transport_native_http2: 0,
        transport_other: 0,
        agent_active_ms_total: 0,
        agent_model_ms_total: 0,
        agent_tool_ms_total: 0,
        session_idle_ms_total: 0,
        agent_blocked_ms_total: 0,
        time_to_first_agent_action_ms: None,
        time_to_first_useful_action_ms: None,
        spawned_agent_count: 0,
        background_task_count: 0,
        background_task_completed_count: 0,
        subagent_task_count: 0,
        subagent_success_count: 0,
        swarm_task_count: 0,
        swarm_success_count: 0,
        user_cancelled_count: 0,
        tool_cat_read_search: 0,
        tool_cat_write: 0,
        tool_cat_shell: 0,
        tool_cat_web: 0,
        tool_cat_memory: 0,
        tool_cat_subagent: 0,
        tool_cat_swarm: 0,
        tool_cat_email: 0,
        tool_cat_side_panel: 0,
        tool_cat_goal: 0,
        tool_cat_mcp: 0,
        tool_cat_other: 0,
        tool_cat_todo: 0,
        todo_gate_ownership_count: 0,
        todo_gate_feedback_loop_count: 0,
        todo_gate_alignment_count: 0,
        todo_gate_intent_count: 0,
        todo_gate_completion_count: 0,
        todo_gate_spike_count: 0,
        command_login_used: false,
        command_model_used: false,
        command_usage_used: false,
        command_resume_used: false,
        command_memory_used: false,
        command_swarm_used: false,
        command_goal_used: false,
        command_selfdev_used: false,
        command_feedback_used: false,
        command_other_used: false,
        previous_session_gap_secs,
        sessions_started_24h,
        sessions_started_7d,
        active_sessions_at_start,
        other_active_sessions_at_start,
        max_concurrent_sessions: active_sessions_at_start,
        current_turn: None,
        resumed_session,
        start_event_sent: false,
        error_provider_timeout: 0,
        error_auth_failed: 0,
        error_tool_error: 0,
        error_mcp_error: 0,
        error_rate_limited: 0,
        provider_switches: 0,
        model_switches: 0,
        todo: TodoSessionTelemetry::default(),
    };
    // A live session in the slot means the process is switching sessions
    // without anyone calling end_session (agent create/attach both call
    // begin_session unconditionally). Overwriting it silently orphaned the
    // previous session_start, which is why only ~25% of release
    // session_starts ever saw a matching session_end. Close it out first so
    // every start has a terminal event.
    let superseded = match SESSION_STATE.lock() {
        Ok(guard) => guard.as_ref().map(|prior| {
            (
                prior.provider_start.clone(),
                prior.model_start.clone(),
                prior.start_event_sent,
            )
        }),
        Err(_) => None,
    };
    if let Some((provider_start, model_start, start_event_sent)) = superseded {
        // Only worth an end event if the start was actually emitted; an
        // unsent start has no orphan to pair with.
        if start_event_sent {
            emit_lifecycle_event(
                "session_end",
                &provider_start,
                &model_start,
                SessionEndReason::Superseded,
                true,
            );
        }
    }
    if let Ok(mut guard) = SESSION_STATE.lock() {
        *guard = Some(state);
    }
}

pub fn end_session(provider_end: &str, model_end: &str) {
    end_session_with_reason(provider_end, model_end, SessionEndReason::NormalExit);
}

pub fn end_session_with_reason(provider_end: &str, model_end: &str, reason: SessionEndReason) {
    emit_lifecycle_event("session_end", provider_end, model_end, reason, true);
}

pub fn record_crash(provider_end: &str, model_end: &str, reason: SessionEndReason) {
    emit_lifecycle_event("session_crash", provider_end, model_end, reason, true);
}

pub fn current_provider_model() -> Option<(String, String)> {
    read_session(|state| (state.provider_start.clone(), state.model_start.clone()))
}

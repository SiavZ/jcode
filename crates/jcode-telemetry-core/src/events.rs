// Purpose: Finalize accumulated turns and build session starts and error summaries.
// Invariants: Consume each turn once and mark a start delivered only if the active session still matches.
// Outbound module/file tree:
// crates/jcode-telemetry-core/src/events.rs
// ├── crates/jcode-logging/src/lib.rs
// ├── crates/jcode-telemetry-core/src/consent.rs
// ├── crates/jcode-telemetry-core/src/delivery.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── crates/jcode-telemetry-core/src/provenance.rs
// ├── crates/jcode-telemetry-core/src/state_support.rs
// ├── crates/jcode-usage-types/src/lib.rs
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-telemetry-core/src/events.rs
// ├── crates/jcode-telemetry-core/src/activity.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── crates/jcode-telemetry-core/src/lifecycle.rs
// ├── crates/jcode-telemetry-core/src/tests/activity.rs
// ├── crates/jcode-telemetry-core/src/tools.rs
// └── crates/jcode-telemetry-core/src/usage.rs
use super::*;

pub(super) fn current_error_counts(state: &SessionTelemetry) -> ErrorCounts {
    ErrorCounts {
        provider_timeout: state.error_provider_timeout,
        auth_failed: state.error_auth_failed,
        tool_error: state.error_tool_error,
        mcp_error: state.error_mcp_error,
        rate_limited: state.error_rate_limited,
    }
}

pub(super) fn has_any_errors(errors: &ErrorCounts) -> bool {
    errors.provider_timeout > 0
        || errors.auth_failed > 0
        || errors.tool_error > 0
        || errors.mcp_error > 0
        || errors.rate_limited > 0
}

pub(super) fn session_has_meaningful_activity(
    state: &SessionTelemetry,
    errors: &ErrorCounts,
) -> bool {
    state.had_user_prompt
        || state.had_assistant_response
        || state.assistant_responses > 0
        || state.tool_calls > 0
        || state.tool_failures > 0
        || state.executed_tool_calls > 0
        || state.feature_memory_used
        || state.feature_swarm_used
        || state.feature_web_used
        || state.feature_email_used
        || state.feature_mcp_used
        || state.feature_side_panel_used
        || state.feature_goal_used
        || state.feature_selfdev_used
        || state.feature_background_used
        || state.feature_subagent_used
        || state.provider_switches > 0
        || state.model_switches > 0
        || has_any_errors(errors)
}

fn emit_turn_end_event(event: TurnEndEvent, mode: DeliveryMode) -> bool {
    logging::debug(&format!(
        "emitting telemetry turn_end turn_index={} reason={}",
        event.turn_index, event.turn_end_reason
    ));
    match serde_json::to_value(&event) {
        Ok(payload) => return send_payload(payload, mode),
        Err(err) => logging::error(&format!("failed to serialize telemetry turn_end: {err}")),
    }
    false
}

pub(super) fn finalize_current_turn(
    id: &str,
    state: &mut SessionTelemetry,
    now: Instant,
    end_reason: &'static str,
    mode: DeliveryMode,
) {
    let Some(turn) = state.current_turn.take() else {
        return;
    };
    let idle_after_turn_ms = now
        .checked_duration_since(turn.last_activity_at)
        .map(|duration| duration.as_millis().min(u128::from(u64::MAX)) as u64)
        .unwrap_or(0);
    let turn_active_duration_ms = turn
        .last_activity_at
        .checked_duration_since(turn.started_at)
        .map(|duration| duration.as_millis().min(u128::from(u64::MAX)) as u64)
        .unwrap_or(0);
    state.agent_active_ms_total = state
        .agent_active_ms_total
        .saturating_add(turn_active_duration_ms);
    state.agent_tool_ms_total = state
        .agent_tool_ms_total
        .saturating_add(turn.tool_latency_total_ms);
    state.agent_model_ms_total = state.agent_model_ms_total.saturating_add(
        turn_active_duration_ms
            .saturating_sub(turn.tool_latency_total_ms.min(turn_active_duration_ms)),
    );
    state.session_idle_ms_total = state
        .session_idle_ms_total
        .saturating_add(idle_after_turn_ms)
        .saturating_add(turn.idle_before_turn_ms.unwrap_or(0));
    let turn_success = turn.assistant_responses > 0
        || turn.executed_tool_successes > 0
        || turn.tests_passed > 0
        || turn.file_write_calls > 0;
    let turn_abandoned =
        !turn_success && turn.tool_failures == 0 && turn.executed_tool_failures == 0;
    let workflow_flags = telemetry_workflow_flags_from_counts(TelemetryWorkflowCounts {
        had_user_prompt: true,
        file_write_calls: turn.file_write_calls,
        tests_run: turn.tests_run,
        tests_passed: turn.tests_passed,
        feature_web_used: turn.feature_web_used,
        feature_background_used: turn.feature_background_used,
        feature_subagent_used: turn.feature_subagent_used,
        feature_swarm_used: turn.feature_swarm_used,
        tool_cat_write: turn.tool_cat_write,
        tool_cat_web: turn.tool_cat_web,
        tool_cat_subagent: turn.tool_cat_subagent,
        tool_cat_swarm: turn.tool_cat_swarm,
    });
    let workflow_chat_only = workflow_flags.chat_only;
    let workflow_coding_used = workflow_flags.coding_used;
    let workflow_research_used = workflow_flags.research_used;
    let workflow_tests_used = workflow_flags.tests_used;
    let workflow_background_used = workflow_flags.background_used;
    let workflow_subagent_used = workflow_flags.subagent_used;
    let workflow_swarm_used = workflow_flags.swarm_used;
    let (schema_version, build_channel, git_checkout, ci, from_cargo) = telemetry_envelope();
    let event = TurnEndEvent {
        event_id: new_event_id(),
        id: id.to_string(),
        session_id: state.session_id.clone(),
        event: "turn_end",
        version: version(),
        os: std::env::consts::OS,
        arch: std::env::consts::ARCH,
        turn_index: turn.turn_index,
        turn_started_ms: turn.started_ms_since_session,
        turn_active_duration_ms,
        idle_before_turn_ms: turn.idle_before_turn_ms,
        idle_after_turn_ms,
        assistant_responses: turn.assistant_responses,
        first_assistant_response_ms: turn.first_assistant_response_ms,
        first_tool_call_ms: turn.first_tool_call_ms,
        first_tool_success_ms: turn.first_tool_success_ms,
        first_file_edit_ms: turn.first_file_edit_ms,
        first_test_pass_ms: turn.first_test_pass_ms,
        tool_calls: turn.tool_calls,
        tool_failures: turn.tool_failures,
        executed_tool_calls: turn.executed_tool_calls,
        executed_tool_successes: turn.executed_tool_successes,
        executed_tool_failures: turn.executed_tool_failures,
        tool_latency_total_ms: turn.tool_latency_total_ms,
        tool_latency_max_ms: turn.tool_latency_max_ms,
        file_write_calls: turn.file_write_calls,
        tests_run: turn.tests_run,
        tests_passed: turn.tests_passed,
        input_tokens: turn.input_tokens,
        output_tokens: turn.output_tokens,
        cache_read_input_tokens: turn.cache_read_input_tokens,
        cache_creation_input_tokens: turn.cache_creation_input_tokens,
        total_tokens: turn.total_tokens,
        feature_memory_used: turn.feature_memory_used,
        feature_swarm_used: turn.feature_swarm_used,
        feature_web_used: turn.feature_web_used,
        feature_email_used: turn.feature_email_used,
        feature_mcp_used: turn.feature_mcp_used,
        feature_side_panel_used: turn.feature_side_panel_used,
        feature_goal_used: turn.feature_goal_used,
        feature_selfdev_used: turn.feature_selfdev_used,
        feature_background_used: turn.feature_background_used,
        feature_subagent_used: turn.feature_subagent_used,
        feature_todo_used: turn.feature_todo_used,
        unique_mcp_servers: turn.unique_mcp_servers.len() as u32,
        tool_cat_read_search: turn.tool_cat_read_search,
        tool_cat_write: turn.tool_cat_write,
        tool_cat_shell: turn.tool_cat_shell,
        tool_cat_web: turn.tool_cat_web,
        tool_cat_memory: turn.tool_cat_memory,
        tool_cat_subagent: turn.tool_cat_subagent,
        tool_cat_swarm: turn.tool_cat_swarm,
        tool_cat_email: turn.tool_cat_email,
        tool_cat_side_panel: turn.tool_cat_side_panel,
        tool_cat_goal: turn.tool_cat_goal,
        tool_cat_mcp: turn.tool_cat_mcp,
        tool_cat_other: turn.tool_cat_other,
        tool_cat_todo: turn.tool_cat_todo,
        todo_gate_ownership_count: turn.todo_gate_ownership_count,
        todo_gate_feedback_loop_count: turn.todo_gate_feedback_loop_count,
        todo_gate_alignment_count: turn.todo_gate_alignment_count,
        todo_gate_intent_count: turn.todo_gate_intent_count,
        todo_gate_completion_count: turn.todo_gate_completion_count,
        todo_gate_spike_count: turn.todo_gate_spike_count,
        workflow_chat_only,
        workflow_coding_used,
        workflow_research_used,
        workflow_tests_used,
        workflow_background_used,
        workflow_subagent_used,
        workflow_swarm_used,
        turn_success,
        turn_abandoned,
        turn_end_reason: end_reason,
        schema_version,
        build_channel,
        is_git_checkout: git_checkout,
        is_ci: ci,
        ran_from_cargo: from_cargo,
    };
    if !emit_turn_end_event(event, mode) {
        logging::debug("telemetry turn_end was not accepted for delivery");
    }
}

pub(super) fn maybe_emit_session_start() {
    if !is_enabled() {
        return;
    }
    let event = {
        let mut guard = match SESSION_STATE.lock() {
            Ok(g) => g,
            Err(_) => return,
        };
        let state = match guard.as_mut() {
            Some(state) => state,
            None => return,
        };
        if state.start_event_sent {
            return;
        }
        let (schema_version, build_channel, git_checkout, ci, from_cargo) = telemetry_envelope();
        SessionStartEvent {
            event_id: new_event_id(),
            id: match get_or_create_id() {
                Some(id) => id,
                None => return,
            },
            session_id: state.session_id.clone(),
            event: "session_start",
            version: version(),
            os: std::env::consts::OS,
            arch: std::env::consts::ARCH,
            provider_start: state.provider_start.clone(),
            model_start: state.model_start.clone(),
            resumed_session: state.resumed_session,
            session_start_hour_utc: utc_hour(state.started_at_utc),
            session_start_weekday_utc: utc_weekday(state.started_at_utc),
            previous_session_gap_secs: state.previous_session_gap_secs,
            sessions_started_24h: state.sessions_started_24h,
            sessions_started_7d: state.sessions_started_7d,
            active_sessions_at_start: state.active_sessions_at_start,
            other_active_sessions_at_start: state.other_active_sessions_at_start,
            schema_version,
            build_channel,
            is_git_checkout: git_checkout,
            is_ci: ci,
            ran_from_cargo: from_cargo,
        }
    };
    if let Ok(payload) = serde_json::to_value(&event)
        && send_payload(payload, DeliveryMode::Background)
        && let Ok(mut guard) = SESSION_STATE.lock()
        && let Some(state) = guard.as_mut()
        && state.session_id == event.session_id
    {
        state.start_event_sent = true;
    }
}

pub(super) fn emit_session_start_for_state(
    id: String,
    state: &SessionTelemetry,
    mode: DeliveryMode,
) -> bool {
    let (schema_version, build_channel, git_checkout, ci, from_cargo) = telemetry_envelope();
    let event = SessionStartEvent {
        event_id: new_event_id(),
        id,
        session_id: state.session_id.clone(),
        event: "session_start",
        version: version(),
        os: std::env::consts::OS,
        arch: std::env::consts::ARCH,
        provider_start: state.provider_start.clone(),
        model_start: state.model_start.clone(),
        resumed_session: state.resumed_session,
        session_start_hour_utc: utc_hour(state.started_at_utc),
        session_start_weekday_utc: utc_weekday(state.started_at_utc),
        previous_session_gap_secs: state.previous_session_gap_secs,
        sessions_started_24h: state.sessions_started_24h,
        sessions_started_7d: state.sessions_started_7d,
        active_sessions_at_start: state.active_sessions_at_start,
        other_active_sessions_at_start: state.other_active_sessions_at_start,
        schema_version,
        build_channel,
        is_git_checkout: git_checkout,
        is_ci: ci,
        ran_from_cargo: from_cargo,
    };
    if let Ok(payload) = serde_json::to_value(&event) {
        return send_payload(payload, mode);
    }
    false
}

// Purpose: Record prompts, responses, memory injection, transport, errors and switches for the active session.
// Invariants: Finalize the prior turn before creating its successor and cap each session error counter at 500.
// Outbound module/file tree:
// crates/jcode-telemetry-core/src/activity.rs
// ├── crates/jcode-logging/src/lib.rs
// ├── crates/jcode-telemetry-core/src/delivery.rs
// ├── crates/jcode-telemetry-core/src/events.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── crates/jcode-telemetry-core/src/onboarding.rs
// ├── crates/jcode-telemetry-core/src/provenance.rs
// ├── crates/jcode-telemetry-core/src/state_support.rs
// ├── crates/jcode-usage-types/src/lib.rs
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-telemetry-core/src/activity.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── crates/jcode-telemetry-core/src/tests.rs
// ├── crates/jcode-telemetry-core/src/tests/activity.rs
// ├── crates/jcode-telemetry-core/src/tests/ownership.rs
// ├── crates/jcode-telemetry-core/tests/session_creation_latency.rs
// ├── crates/jcode-tui/src/tui/app/turn/response.rs
// └── crates/jcode-tui/src/tui/app/turn/tool_events.rs
use super::*;

impl TurnTelemetry {
    fn new(
        turn_index: u32,
        started_at: Instant,
        started_ms_since_session: u64,
        idle_before_turn_ms: Option<u64>,
    ) -> Self {
        Self {
            turn_index,
            started_at,
            last_activity_at: started_at,
            started_ms_since_session,
            idle_before_turn_ms,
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
        }
    }
}

pub fn record_turn() {
    let id = get_or_create_id();
    let mut prompt_event = None;
    let mut first_prompt = false;
    if let Ok(mut guard) = SESSION_STATE.lock()
        && let Some(ref mut state) = *guard
    {
        let now = Instant::now();
        let previous_last_activity = state
            .current_turn
            .as_ref()
            .map(|turn| turn.last_activity_at);
        if let Some(ref id) = id {
            finalize_current_turn(id, state, now, "next_user_prompt", DeliveryMode::Background);
        }
        state.turns += 1;
        first_prompt = state.turns == 1;
        logging::debug(&format!("recording telemetry turn index={}", state.turns));
        state.had_user_prompt = true;
        let idle_before_turn_ms = previous_last_activity.and_then(|last| {
            now.checked_duration_since(last)
                .map(|duration| duration.as_millis().min(u128::from(u64::MAX)) as u64)
        });
        state.current_turn = Some(TurnTelemetry::new(
            state.turns,
            now,
            now_ms_since(state.started_at),
            idle_before_turn_ms,
        ));
        if let Some(ref id) = id {
            let (schema_version, build_channel, git_checkout, ci, from_cargo) =
                telemetry_envelope();
            prompt_event = Some(serde_json::json!({
                "event_id": new_event_id(),
                "id": id,
                "session_id": state.session_id,
                "event": "prompt_submitted",
                "version": version(),
                "os": std::env::consts::OS,
                "arch": std::env::consts::ARCH,
                "turn_index": state.turns,
                "schema_version": schema_version,
                "build_channel": build_channel,
                "is_git_checkout": git_checkout,
                "is_ci": ci,
                "ran_from_cargo": from_cargo,
            }));
        }
    }
    if let Some(payload) = prompt_event {
        let mode = if first_prompt {
            // Short `jcode run` invocations can exit before the background
            // worker starts. Bound the first prompt's delivery so every active
            // installation has an immediate durable activity anchor.
            DeliveryMode::Blocking(BLOCKING_FIRST_PROMPT_TIMEOUT)
        } else {
            DeliveryMode::Background
        };
        if !send_payload(payload, mode) {
            logging::debug("telemetry prompt_submitted was not accepted for delivery");
        }
    }
    emit_onboarding_step_once("first_prompt_sent", None, None);
    maybe_emit_session_start();
}

pub fn record_assistant_response() {
    if let Ok(mut guard) = SESSION_STATE.lock()
        && let Some(ref mut state) = *guard
    {
        let now = Instant::now();
        if state.first_assistant_response_ms.is_none() {
            state.first_assistant_response_ms = Some(now_ms_since(state.started_at));
        }
        state.had_assistant_response = true;
        state.assistant_responses += 1;
        if let Some(turn) = state.current_turn.as_mut() {
            if turn.first_assistant_response_ms.is_none() {
                turn.first_assistant_response_ms = Some(now_ms_since(turn.started_at));
            }
            turn.assistant_responses += 1;
            update_turn_activity_timestamp(turn, now);
        }
    }
    emit_onboarding_step_once("first_assistant_response", None, None);
    maybe_emit_session_start();
}

pub fn record_memory_injected(_count: usize, _age_ms: u64) {
    if let Ok(mut guard) = SESSION_STATE.lock()
        && let Some(ref mut state) = *guard
    {
        state.feature_memory_used = true;
        if let Some(turn) = state.current_turn.as_mut() {
            turn.feature_memory_used = true;
            update_turn_activity_timestamp(turn, Instant::now());
        }
    }
    maybe_emit_session_start();
}

pub fn record_tool_call() {
    if let Ok(mut guard) = SESSION_STATE.lock()
        && let Some(ref mut state) = *guard
    {
        let now = Instant::now();
        state.tool_calls += 1;
        if state.first_tool_call_ms.is_none() {
            state.first_tool_call_ms = Some(now_ms_since(state.started_at));
        }
        if let Some(turn) = state.current_turn.as_mut() {
            turn.tool_calls += 1;
            if turn.first_tool_call_ms.is_none() {
                turn.first_tool_call_ms = Some(now_ms_since(turn.started_at));
            }
            update_turn_activity_timestamp(turn, now);
        }
    }
    maybe_emit_session_start();
}

pub fn record_tool_failure() {
    if let Ok(mut guard) = SESSION_STATE.lock()
        && let Some(ref mut state) = *guard
    {
        state.tool_failures += 1;
        if let Some(turn) = state.current_turn.as_mut() {
            turn.tool_failures += 1;
            update_turn_activity_timestamp(turn, Instant::now());
        }
    }
    maybe_emit_session_start();
}

pub fn record_connection_type(connection: &str) {
    if let Ok(mut guard) = SESSION_STATE.lock()
        && let Some(ref mut state) = *guard
    {
        let normalized = sanitize_telemetry_label(connection).to_ascii_lowercase();
        if normalized.contains("websocket/persistent-reuse") {
            state.transport_persistent_ws_reuse += 1;
        } else if normalized.contains("websocket/persistent-fresh")
            || normalized.contains("websocket/persistent")
        {
            state.transport_persistent_ws_fresh += 1;
        } else if normalized.contains("native http2") {
            state.transport_native_http2 += 1;
        } else if normalized.contains("cli subprocess") {
            state.transport_cli_subprocess += 1;
        } else if normalized.starts_with("https") {
            state.transport_https += 1;
        } else {
            state.transport_other += 1;
        }
        if let Some(turn) = state.current_turn.as_mut() {
            update_turn_activity_timestamp(turn, Instant::now());
        }
    }
    maybe_emit_session_start();
}

pub fn record_error(category: ErrorCategory) {
    /// Per-session ceiling for each error counter. A runaway retry loop once
    /// logged 18k+ auth failures in one session, which distorted daily sums
    /// (one session looked like a fleet-wide auth outage). Past a few hundred
    /// occurrences the count carries no extra diagnostic signal, only skew.
    const ERROR_COUNT_SESSION_CAP: u32 = 500;

    fn capped_increment(counter: &mut u32) {
        *counter = counter.saturating_add(1).min(ERROR_COUNT_SESSION_CAP);
    }

    if let Ok(mut guard) = SESSION_STATE.lock()
        && let Some(ref mut state) = *guard
    {
        if let Some(turn) = state.current_turn.as_mut() {
            update_turn_activity_timestamp(turn, Instant::now());
        }
        match category {
            ErrorCategory::ProviderTimeout => {
                capped_increment(&mut state.error_provider_timeout);
            }
            ErrorCategory::AuthFailed => {
                capped_increment(&mut state.error_auth_failed);
            }
            ErrorCategory::ToolError => {
                capped_increment(&mut state.error_tool_error);
            }
            ErrorCategory::McpError => {
                capped_increment(&mut state.error_mcp_error);
            }
            ErrorCategory::RateLimited => {
                capped_increment(&mut state.error_rate_limited);
            }
        }
    }
    maybe_emit_session_start();
}

pub fn record_provider_switch() {
    if let Ok(mut guard) = SESSION_STATE.lock()
        && let Some(ref mut state) = *guard
    {
        if let Some(turn) = state.current_turn.as_mut() {
            update_turn_activity_timestamp(turn, Instant::now());
        }
        state.provider_switches = state.provider_switches.saturating_add(1);
    }
    maybe_emit_session_start();
}

pub fn record_model_switch() {
    if let Ok(mut guard) = SESSION_STATE.lock()
        && let Some(ref mut state) = *guard
    {
        if let Some(turn) = state.current_turn.as_mut() {
            update_turn_activity_timestamp(turn, Instant::now());
        }
        state.model_switches = state.model_switches.saturating_add(1);
    }
    maybe_emit_session_start();
}

pub fn record_user_cancelled() {
    if let Ok(mut guard) = SESSION_STATE.lock()
        && let Some(ref mut state) = *guard
    {
        state.user_cancelled_count = state.user_cancelled_count.saturating_add(1);
        if let Some(turn) = state.current_turn.as_mut() {
            update_turn_activity_timestamp(turn, Instant::now());
        }
    }
    maybe_emit_session_start();
}

// Purpose: Check error caps, per-turn counters, gate totals, transport buckets and session replacement.
// Invariants: Require queued supersession and bounded blocking delivery during shutdown.
// Outbound module/file tree:
// crates/jcode-telemetry-core/src/tests/activity.rs
// ├── crates/jcode-telemetry-core/src/activity.rs
// ├── crates/jcode-telemetry-core/src/delivery.rs
// ├── crates/jcode-telemetry-core/src/events.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── crates/jcode-telemetry-core/src/session.rs
// ├── crates/jcode-telemetry-core/src/tests.rs
// ├── crates/jcode-telemetry-core/src/tools.rs
// ├── crates/jcode-telemetry-core/src/usage.rs
// ├── crates/jcode-usage-types/src/lib.rs
// ├── external: serde_json [test]
// └── external: std [test]
use super::*;

pub(super) fn assert_prompt_submitted() {
    let payloads = TEST_EMITTED_PAYLOADS.lock().unwrap().clone();
    let prompt = payloads
        .iter()
        .find(|payload| payload["event"] == "prompt_submitted")
        .expect("prompt_submitted should be emitted before turn completion");
    assert_eq!(prompt["turn_index"], 1);
    assert!(prompt["session_id"].is_string());
}

pub(super) fn check_error_buckets() {
    record_error(ErrorCategory::ProviderTimeout);
    record_error(ErrorCategory::ProviderTimeout);
    record_error(ErrorCategory::ToolError);
    {
        let guard = SESSION_STATE.lock().unwrap();
        let state = guard.as_ref().expect("session telemetry state");
        assert_eq!(state.error_provider_timeout, 2);
        assert_eq!(state.error_tool_error, 1);
        let errors = current_error_counts(state);
        assert_eq!(errors.provider_timeout, 2);
        assert_eq!(errors.tool_error, 1);
    }
}

pub(super) fn check_error_cap() {
    // A runaway retry loop once logged 18k+ auth failures in one session and
    // distorted daily aggregates. The counter must saturate at the cap.
    for _ in 0..600 {
        record_error(ErrorCategory::AuthFailed);
    }
    {
        let guard = SESSION_STATE.lock().unwrap();
        let state = guard.as_ref().expect("session telemetry state");
        assert_eq!(state.error_auth_failed, 500);
    }
}

pub(super) fn check_errors_before_start() {
    record_error(ErrorCategory::AuthFailed);
    record_provider_switch();
    record_model_switch();
    begin_session_with_mode("openai", "gpt-5.4", None, false);
    {
        let guard = SESSION_STATE.lock().unwrap();
        let state = guard.as_ref().expect("session telemetry state");
        assert_eq!(state.error_auth_failed, 0);
        assert_eq!(state.provider_switches, 0);
        assert_eq!(state.model_switches, 0);
    }
}

pub(super) fn check_token_totals() {
    record_turn();
    record_token_usage(100, 25, Some(200), Some(10));
    record_token_usage(50, 5, None, Some(2));

    {
        let guard = SESSION_STATE.lock().unwrap();
        let state = guard.as_ref().expect("session telemetry state");
        assert_eq!(state.input_tokens, 150);
        assert_eq!(state.output_tokens, 30);
        assert_eq!(state.cache_read_input_tokens, 200);
        assert_eq!(state.cache_creation_input_tokens, 12);
        assert_eq!(state.total_tokens, 392);
        let turn = state.current_turn.as_ref().expect("current turn");
        assert_eq!(turn.input_tokens, 150);
        assert_eq!(turn.output_tokens, 30);
        assert_eq!(turn.cache_read_input_tokens, 200);
        assert_eq!(turn.cache_creation_input_tokens, 12);
        assert_eq!(turn.total_tokens, 392);
    }
}

pub(super) fn check_tool_gates() {
    record_turn();
    record_tool_execution("todo", &serde_json::json!({}), true, 5);
    record_tool_execution("todo", &serde_json::json!({}), true, 5);
    record_todo_gate(TodoGateKind::Ownership);
    record_todo_gate(TodoGateKind::ClosedFeedbackLoop);
    record_todo_gate(TodoGateKind::Alignment);
    record_todo_gate(TodoGateKind::IntentUnderstanding);
    record_todo_gate(TodoGateKind::Completion);
    record_todo_gate(TodoGateKind::ConfidenceSpike);
    record_todo_gate(TodoGateKind::ClosedFeedbackLoop);
    record_todo_gate(TodoGateKind::FeedbackLoopRelevance);
    record_todo_gate(TodoGateKind::FeedbackLoopCoverage);

    {
        let guard = SESSION_STATE.lock().unwrap();
        let state = guard.as_ref().expect("session telemetry state");
        assert_eq!(state.tool_cat_todo, 2);
        assert!(state.feature_todo_used);
        assert_eq!(state.tool_cat_other, 0);
        assert_eq!(state.todo_gate_ownership_count, 1);
        assert_eq!(state.todo_gate_feedback_loop_count, 4);
        assert_eq!(state.todo_gate_alignment_count, 1);
        assert_eq!(state.todo_gate_intent_count, 1);
        assert_eq!(state.todo_gate_completion_count, 1);
        assert_eq!(state.todo_gate_spike_count, 1);
        let turn = state.current_turn.as_ref().expect("current turn");
        assert_eq!(turn.tool_cat_todo, 2);
        assert!(turn.feature_todo_used);
        assert_eq!(turn.todo_gate_ownership_count, 1);
        assert_eq!(turn.todo_gate_feedback_loop_count, 4);
        assert_eq!(turn.todo_gate_alignment_count, 1);
        assert_eq!(turn.todo_gate_intent_count, 1);
        assert_eq!(turn.todo_gate_completion_count, 1);
        assert_eq!(turn.todo_gate_spike_count, 1);
    }
}

pub(super) fn check_transports() {
    record_connection_type("websocket/persistent-fresh");
    record_connection_type("websocket/persistent-reuse");
    record_connection_type("https/sse");
    record_connection_type("native http2");
    record_connection_type("cli subprocess");
    record_connection_type("weird-transport");

    {
        let guard = SESSION_STATE.lock().unwrap();
        let state = guard.as_ref().expect("session telemetry state");
        assert_eq!(state.transport_persistent_ws_fresh, 1);
        assert_eq!(state.transport_persistent_ws_reuse, 1);
        assert_eq!(state.transport_https, 1);
        assert_eq!(state.transport_native_http2, 1);
        assert_eq!(state.transport_cli_subprocess, 1);
        assert_eq!(state.transport_other, 1);
    }
}

pub(super) fn check_session_replacement() {
    begin_session("prov-a", "model-a");
    let first_id = SESSION_STATE
        .lock()
        .unwrap()
        .as_ref()
        .map(|s| s.session_id.clone());

    begin_session("prov-b", "model-b");
    let second = SESSION_STATE.lock().unwrap();
    let second_state = second.as_ref().expect("second session should be live");

    assert_ne!(
        first_id.as_deref(),
        Some(second_state.session_id.as_str()),
        "second begin_session should install a distinct session"
    );
    assert_eq!(second_state.provider_start, "prov-b");
    assert!(
        !second_state.start_event_sent,
        "a fresh session must not inherit the superseded session's sent flag"
    );
    drop(second);
}

pub(super) fn check_superseded_delivery() {
    let first_id = SESSION_STATE
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .session_id
        .clone();
    TEST_EMITTED_PAYLOADS.lock().unwrap().clear();
    TEST_DELIVERY_MODES.lock().unwrap().clear();

    begin_session("test", "second");

    let payloads = TEST_EMITTED_PAYLOADS.lock().unwrap().clone();
    let events: Vec<_> = payloads
        .iter()
        .map(|p| p["event"].as_str().unwrap())
        .collect();
    assert_eq!(events, ["turn_end", "session_end", "todo_session"]);
    assert_eq!(payloads[0]["session_id"], first_id);
    assert_eq!(payloads[0]["turn_end_reason"], "superseded");
    assert_eq!(payloads[1]["session_id"], first_id);
    assert_eq!(payloads[1]["end_reason"], "superseded");
    let modes = TEST_DELIVERY_MODES.lock().unwrap();
    assert_eq!(modes.len(), payloads.len());
    assert!(modes.iter().all(|m| matches!(m, DeliveryMode::Background)));
    let state = SESSION_STATE.lock().unwrap();
    assert_eq!(state.as_ref().unwrap().model_start, "second");
    assert!(!state.as_ref().unwrap().start_event_sent);
}

pub(super) fn assert_shutdown_delivery() {
    let modes = TEST_DELIVERY_MODES.lock().unwrap();
    assert_eq!(modes.len(), 3);
    assert!(modes.iter().all(
        |m| matches!(m, DeliveryMode::Blocking(timeout) if *timeout == BLOCKING_LIFECYCLE_TIMEOUT)
    ));
    assert!(SESSION_STATE.lock().unwrap().is_none());
}

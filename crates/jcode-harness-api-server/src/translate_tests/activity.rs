// Purpose: Check usage, progress, wake notifications and observed turn lifetimes.
// Invariants: Late snapshots cannot undo newer activity and control completions cannot end observer turns.
// Outbound module/file tree:
// crates/jcode-harness-api-server/src/translate_tests/activity.rs
// ├── crates/jcode-harness-api-server/src/translate/events.rs
// ├── crates/jcode-harness-api-server/src/translate/requests.rs
// ├── crates/jcode-harness-api-server/src/translate_tests.rs
// ├── crates/jcode-harness-api/src/lib.rs
// └── external: serde_json [test]

use super::*;

#[test]
fn token_usage_preserves_cache_creation_and_missing_counters() {
    let mut state = BridgeState {
        session_id: Some("s1".into()),
        ..Default::default()
    };
    for cache_creation_input in [None, Some(0), Some(42)] {
        let mut legacy = json!({
            "type": "tokens", "input": 10, "output": 5, "cache_read_input": 2
        });
        if let Some(tokens) = cache_creation_input {
            legacy["cache_creation_input"] = json!(tokens);
        }
        let frames = state.legacy_event_to_api(&legacy);
        assert_eq!(frames.len(), 1);
        assert_eq!(
            frames[0].event,
            ApiEvent::TokenUsage {
                session_id: "s1".into(),
                input: 10,
                output: 5,
                cache_read_input: Some(2),
                cache_creation_input,
                effective_budget: None,
            }
        );
    }
}

#[test]
fn kv_cache_miss_is_forwarded_with_session() {
    let mut state = BridgeState {
        session_id: Some("s1".into()),
        ..Default::default()
    };
    let wire = serde_json::to_value(jcode_protocol_like_kv_miss()).unwrap();
    let frames = state.legacy_event_to_api(&wire);
    assert_eq!(
        frames.iter().map(|f| f.event.clone()).collect::<Vec<_>>(),
        vec![ApiEvent::KvCacheMiss {
            session_id: "s1".into(),
            reason: "prefix_changed".into(),
            harness_caused: true,
            missed_tokens: 46_000,
            expected_tokens: 50_000,
            read_tokens: 4_000,
            documented_cause: None,
            message: "KV cache miss: ~46K tokens resent".into(),
        }]
    );
}

fn jcode_protocol_like_kv_miss() -> Value {
    json!({
        "type": "kv_cache_miss", "reason": "prefix_changed", "harness_caused": true,
        "missed_tokens": 46_000, "expected_tokens": 50_000, "read_tokens": 4_000,
        "message": "KV cache miss: ~46K tokens resent"
    })
}

#[test]
fn connection_phase_is_forwarded_to_api_clients() {
    let mut state = state_with_session();
    let frames = state.legacy_event_to_api(&json!({
        "type": "connection_phase",
        "phase": "sending request",
    }));

    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0].reply_to, None);
    assert_eq!(
        frames[0].event,
        ApiEvent::ConnectionPhase {
            session_id: "s1".into(),
            phase: "sending request".into(),
        }
    );
}

#[test]
fn wake_request_is_forwarded_with_explicit_session_and_payload() {
    let mut state = state_with_session();
    let frames = state.legacy_event_to_api(&json!({
        "type": "wake_requested",
        "session_id": "target",
        "reason": "background_task_completed",
        "notification": "finished",
    }));
    assert_eq!(frames.len(), 1);
    assert_eq!(
        frames[0].event,
        ApiEvent::WakeRequested {
            session_id: "target".into(),
            reason: "background_task_completed".into(),
            notification: "finished".into(),
        }
    );
}

/// A turn that fails ends with `error` instead of `done`. The bridge must let
/// go of the pending message, or a later unrelated `done` reusing that legacy
/// id would be reported to the client as this turn finally finishing, and a
/// client that trusts `turn_done` would unblock on a turn that never ran.
#[test]
fn a_failed_turn_clears_the_pending_message() {
    let mut state = state_with_session();
    let out = state.api_request_to_legacy(&json!({
        "req": "send_message", "id": 11, "content": "hi",
    }));
    let Outbound::Legacy(message) = &out[0] else {
        panic!("expected a legacy message");
    };
    let legacy_id = message["id"].as_u64().expect("a legacy id");

    let frames = state.legacy_event_to_api(&json!({
        "type": "error", "id": legacy_id, "message": "dns error",
    }));
    assert!(
        frames
            .iter()
            .any(|frame| matches!(frame.event, ApiEvent::Error { .. })),
        "the failure was not forwarded"
    );

    // The same id arriving as `done` afterwards is no longer this turn.
    let frames = state.legacy_event_to_api(&json!({"type": "done", "id": legacy_id}));
    assert!(
        !frames
            .iter()
            .any(|frame| matches!(frame.event, ApiEvent::TurnDone { .. })),
        "a failed turn reported a second, phantom completion"
    );
}

#[test]
fn background_notifications_become_progress_events() {
    let mut state = state_with_session();
    let frames = state.legacy_event_to_api(&json!({
        "type": "notification",
        "from_session": "background_task",
        "message": "**Background task progress** `t9` · `bash`\n\n[#####-----] 50% · Running tests (reported)",
    }));
    assert_eq!(frames.len(), 1);
    match &frames[0].event {
        ApiEvent::BackgroundProgress {
            session_id,
            task_id,
            percent,
            done,
            ..
        } => {
            assert_eq!(session_id, "s1");
            assert_eq!(task_id, "t9");
            assert_eq!(*percent, Some(50.0));
            assert!(!done);
        }
        other => panic!("unexpected background event: {other:?}"),
    }
}

/// A DM or a shared-context push is not progress, and inventing a bar for it
/// would put a phantom task on every client's screen.
#[test]
fn unrelated_notifications_are_dropped() {
    let mut state = state_with_session();
    let frames = state.legacy_event_to_api(&json!({
        "type": "notification",
        "from_session": "fox",
        "message": "hello from another agent",
    }));
    assert!(frames.is_empty());
}

#[test]
fn observer_and_server_initiated_turns_finish_without_a_local_message_id() {
    for id in [0, 999_999] {
        let mut state = state_with_session();
        state.legacy_event_to_api(&json!({"type":"text_delta", "text":"finished"}));
        let frames = state.legacy_event_to_api(&json!({"type":"done", "id":id}));
        assert!(
            matches!(&frames.last().unwrap().event, ApiEvent::TurnDone { session_id, .. } if session_id == "s1")
        );
        assert!(
            state
                .legacy_event_to_api(&json!({"type":"done", "id":id}))
                .is_empty()
        );
    }
}

#[test]
fn observer_turn_ignores_control_done_even_after_the_control_reply() {
    let mut state = state_with_session();
    let actions = state.api_request_to_legacy(
        &json!({"req":"notify_auth_changed", "provider":"openai", "id":22, "session_id":"s1"}),
    );
    let Outbound::Legacy(control) = &actions[0] else {
        panic!()
    };
    state.legacy_event_to_api(&json!({"type":"ack", "id":control["id"]}));
    state.legacy_event_to_api(&json!({"type":"text_delta", "text":"still working"}));
    assert!(
        state
            .legacy_event_to_api(&json!({"type":"done", "id":control["id"]}))
            .is_empty()
    );
    assert!(state.observed_turn_active);
    assert!(matches!(
        state
            .legacy_event_to_api(&json!({"type":"done", "id":0}))
            .last()
            .unwrap()
            .event,
        ApiEvent::TurnDone { .. }
    ));
}

#[test]
fn reconnect_activity_is_forwarded_and_busy_attach_can_finish_without_more_text() {
    for active in [false, true] {
        let mut state = BridgeState::default();
        let actions = state
            .api_request_to_legacy(&json!({"req":"attach_session", "id":22, "session_id":"s1"}));
        let Outbound::Legacy(probe) = &actions[1] else {
            panic!()
        };
        let frames = state.legacy_event_to_api(
            &json!({"type":"state", "id":probe["id"], "session_id":"s1", "is_processing":active}),
        );
        assert!(
            matches!(&frames[1].event, ApiEvent::SessionStatus { status, .. } if status == if active { "running" } else { "idle" })
        );
        let Outbound::Legacy(subscribe) = &actions[0] else {
            panic!()
        };
        assert!(
            state
                .legacy_event_to_api(&json!({"type":"done", "id":subscribe["id"]}))
                .is_empty()
        );
        let done = state.legacy_event_to_api(&json!({"type":"done", "id":0}));
        assert_eq!(!done.is_empty(), active);
    }
}

#[test]
fn history_activity_is_forwarded_but_catalog_history_is_not_a_turn_boundary() {
    let mut state = state_with_session();
    for active in [true, false] {
        let actions =
            state.api_request_to_legacy(&json!({"req":"get_history", "id":22, "session_id":"s1"}));
        let Outbound::Legacy(probe) = &actions[0] else {
            panic!()
        };
        let frames = state.legacy_event_to_api(&json!({"type":"history", "id":probe["id"], "session_id":"s1", "messages":[], "activity":{"is_processing":active}}));
        assert!(
            matches!(&frames[1].event, ApiEvent::SessionStatus { status, .. } if status == if active { "running" } else { "idle" })
        );
    }
    assert!(
        state
            .legacy_event_to_api(
                &json!({"type":"history", "id":999999, "activity":{"is_processing":false}})
            )
            .is_empty()
    );
}

#[test]
fn delayed_history_activity_cannot_resurrect_or_stop_a_newer_turn() {
    for active in [true, false] {
        let mut state = state_with_session();
        state.legacy_event_to_api(&json!({"type":"text_delta", "text":"first"}));
        let actions =
            state.api_request_to_legacy(&json!({"req":"get_history", "id":22, "session_id":"s1"}));
        let Outbound::Legacy(probe) = &actions[0] else {
            panic!()
        };
        state.legacy_event_to_api(&json!({"type":"done", "id":0}));
        if !active {
            state.legacy_event_to_api(&json!({"type":"text_delta", "text":"next"}));
        }
        let frames = state.legacy_event_to_api(&json!({"type":"history", "id":probe["id"], "messages":[], "activity":{"is_processing":active}}));
        assert_eq!(
            frames.len(),
            3,
            "history, panel and applets only, no stale activity"
        );
        assert_eq!(state.observed_turn_active, !active);
    }
}

// Purpose: Test structured commands, compaction, rename, save and environment changes during a turn.
// Invariants: Capability checks precede commands and a rejected mutation leaves the concurrent turn active.
// Outbound module/file tree:
// crates/jcode-harness-api-server/src/translate_tests/controls.rs
// ├── crates/jcode-harness-api-server/src/translate/events.rs
// ├── crates/jcode-harness-api-server/src/translate/requests.rs
// ├── crates/jcode-harness-api-server/src/translate_tests.rs
// ├── crates/jcode-harness-api/src/lib.rs
// └── external: serde_json [test]

use super::*;

#[test]
fn fallible_controls_wait_for_terminal_reply_without_settling_concurrent_turn() {
    for scoped in [false, true] {
        for (request, terminal, error) in [
            (
                json!({"req":"set_session_env","env":{"BAD=KEY":"v"}}),
                "done",
                "Invalid session environment",
            ),
            (
                json!({"req":"set_session_saved","saved":true}),
                "done",
                "Agent is busy",
            ),
            (
                json!({"req":"rename_session","title":"name"}),
                "done",
                "Agent is busy",
            ),
            (json!({"req":"clear"}), "done", "Agent is busy"),
            (
                json!({"req":"applet_action","instance":"missing","action":{}}),
                "done",
                "Applet not found",
            ),
            (
                json!({"req":"close_applet","instance":"missing"}),
                "done",
                "Applet not found",
            ),
            (
                json!({"req":"rewind","message_index":1}),
                "history",
                "Cannot rewind while a turn is processing.",
            ),
            (
                json!({"req":"rewind_undo"}),
                "history",
                "Cannot undo rewind while a turn is processing.",
            ),
        ] {
            for succeeds in [false, true] {
                let mut state = BridgeState {
                    session_id: Some("s1".into()),
                    observed_turn_active: true,
                    pending_message_id: Some(999),
                    ..Default::default()
                };
                if scoped {
                    state.legacy_event_to_api(&json!({"type":"turn_started","identity":{"runtime_generation":"runtime","turn_id":99}}));
                }
                let mut request = request.clone();
                request["id"] = json!(7);
                request["session_id"] = json!("s1");
                let actions = state.api_request_to_legacy(&request);
                let [Outbound::Legacy(legacy)] = actions.as_slice() else {
                    panic!("{request}: {actions:?}");
                };
                let id = legacy["id"].clone();
                assert!(
                    state
                        .legacy_event_to_api(&json!({"type":"ack","id":id}))
                        .is_empty(),
                    "{request}"
                );
                assert_eq!(state.pending_simple.len(), 1);
                // Unrelated acknowledgement must not consume this control.
                assert!(
                    state
                        .legacy_event_to_api(&json!({"type":"ack","id":123456}))
                        .is_empty()
                );
                assert_eq!(state.pending_simple.len(), 1);
                let event = if succeeds {
                    json!({"type":terminal,"id":id,"session_id":"s1","messages":[]})
                } else {
                    json!({"type":"error","id":id,"message":error})
                };
                assert_eq!(
                    state.legacy_event_to_api(&event),
                    vec![ServerFrame::reply(
                        7,
                        if succeeds {
                            ApiEvent::Ok
                        } else {
                            ApiEvent::Error {
                                code: ErrorCode::Internal,
                                message: error.into(),
                            }
                        }
                    )],
                    "{request}, scoped={scoped}, succeeds={succeeds}"
                );
                assert!(state.pending_simple.is_empty());
                assert!(state.pending_control_done_ids.is_empty());
                assert!(state.observed_turn_active);
                assert_eq!(state.pending_message_id, Some(999));
                if scoped {
                    assert!(state.turn_fence.active());
                }
            }
        }
    }
}

#[test]
fn runtime_commands_are_capability_gated_and_never_send_a_prompt() {
    let request = json!({"id": 501, "req": "runtime_command", "session_id": "s1", "command": "memory", "args": ["status"]});
    let mut state = BridgeState {
        session_id: Some("s1".into()),
        ..Default::default()
    };
    let output = state.api_request_to_legacy(&request);
    assert!(matches!(
        &output[..],
        [Outbound::Reply(ServerFrame {
            event: ApiEvent::Error { .. },
            ..
        })]
    ));
    state.runtime_commands_supported = true;
    let output = state.api_request_to_legacy(&request);
    let [Outbound::Legacy(legacy)] = &output[..] else {
        panic!("expected native runtime command")
    };
    assert_eq!(legacy["type"], "runtime_command");
    assert_eq!(legacy["command"], "memory");
    assert_eq!(legacy["args"], json!(["status"]));
    assert!(legacy.get("content").is_none());
    let frames = state.legacy_event_to_api(&json!({"type": "runtime_command_result", "id": legacy["id"], "command": "memory", "data": {"enabled": true}, "message": "Memory on"}));
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0].reply_to, Some(501));
    assert!(
        matches!(&frames[0].event, ApiEvent::RuntimeCommandResult { session_id, command: jcode_harness_api::RuntimeCommand::Memory, .. } if session_id == "s1")
    );
}

#[test]
fn runtime_commands_reject_wrong_session_unknown_commands_and_malformed_args() {
    let mut state = BridgeState {
        session_id: Some("s1".into()),
        runtime_commands_supported: true,
        ..Default::default()
    };
    for request in [
        json!({"id": 1, "req": "runtime_command", "session_id": "s2", "command": "memory"}),
        json!({"id": 2, "req": "runtime_command", "session_id": "s1", "command": "nonexistent"}),
        json!({"id": 3, "req": "runtime_command", "session_id": "s1", "command": "memory", "args": "on"}),
    ] {
        let output = state.api_request_to_legacy(&request);
        assert!(matches!(
            &output[..],
            [Outbound::Reply(ServerFrame {
                event: ApiEvent::Error { .. },
                ..
            })]
        ));
    }
    assert!(state.pending_simple.is_empty());
}

/// Compaction can be refused (nothing to compact, a turn in flight) and the
/// daemon says so with `success: false`, not an error frame. Telling the
/// client "done" would claim work that never happened.
#[test]
fn a_refused_compaction_is_an_error_not_a_success() {
    let mut state = state_with_session();
    let out = state.api_request_to_legacy(&json!({"id": 6, "req": "compact"}));
    let legacy_id = match &out[0] {
        Outbound::Legacy(value) => value["id"].as_u64().unwrap(),
        _ => unreachable!(),
    };
    let frames = state.legacy_event_to_api(&json!({
        "type": "compact_result", "id": legacy_id,
        "message": "nothing to compact", "success": false,
    }));
    match &frames[0].event {
        ApiEvent::Error { message, .. } => assert_eq!(message, "nothing to compact"),
        other => panic!("unexpected: {other:?}"),
    }
}

#[test]
fn a_scheduled_compaction_reports_its_status() {
    let mut state = state_with_session();
    let out = state.api_request_to_legacy(&json!({"id": 6, "req": "compact"}));
    let legacy_id = match &out[0] {
        Outbound::Legacy(value) => value["id"].as_u64().unwrap(),
        _ => unreachable!(),
    };
    let frames = state.legacy_event_to_api(&json!({
        "type": "compact_result", "id": legacy_id,
        "message": "compacting in the background", "success": true,
    }));
    match &frames[0].event {
        ApiEvent::Compacted { message, .. } => assert_eq!(message, "compacting in the background"),
        other => panic!("unexpected: {other:?}"),
    }
}

/// Saving forwards the flag and label so the daemon can title the session.
#[test]
fn set_session_saved_forwards_flag_and_label() {
    let mut state = state_with_session();
    let save = state.api_request_to_legacy(&json!({
        "id": 7, "req": "set_session_saved", "saved": true, "label": "yc mcp",
    }));
    match &save[0] {
        Outbound::Legacy(value) => {
            assert_eq!(value["type"], "set_session_saved");
            assert_eq!(value["saved"], true);
            assert_eq!(value["label"], "yc mcp");
        }
        other => panic!("unexpected: {other:?}"),
    }
    let unsave = state.api_request_to_legacy(&json!({
        "id": 8, "req": "set_session_saved", "saved": false,
    }));
    match &unsave[0] {
        Outbound::Legacy(value) => {
            assert_eq!(value["saved"], false);
            assert!(value.get("label").is_none());
        }
        other => panic!("unexpected: {other:?}"),
    }
}

#[test]
fn set_session_env_requires_attachment_and_forwards_replacement() {
    let mut state = state_with_session();
    for env in [json!({"TOKEN": "private-secret", "EMPTY": ""}), json!({})] {
        let output = state.api_request_to_legacy(&json!({
            "id": 7, "req": "set_session_env", "env": env,
        }));
        let [Outbound::Legacy(legacy)] = &output[..] else {
            panic!("expected legacy setter");
        };
        assert_eq!(legacy["type"], "set_session_env");
        assert_eq!(legacy["env"], env);
    }
    for env in [Value::Null, json!([]), json!({"TOKEN": 42})] {
        let output = state.api_request_to_legacy(&json!({
            "id": 8, "req": "set_session_env", "env": env,
        }));
        assert!(matches!(
            &output[..],
            [Outbound::Reply(ServerFrame {
                event: ApiEvent::Error { .. },
                ..
            })]
        ));
    }
    let output = BridgeState::default().api_request_to_legacy(&json!({
        "id": 9, "req": "set_session_env", "env": {},
    }));
    assert!(matches!(
        &output[..],
        [Outbound::Reply(ServerFrame {
            event: ApiEvent::Error { .. },
            ..
        })]
    ));
}

/// Clearing a title is distinct from setting an empty one, so an absent title
/// must not be sent as `""`, which the daemon would store as a real title.
#[test]
fn renaming_distinguishes_clearing_from_setting() {
    let mut state = state_with_session();
    let set = state.api_request_to_legacy(&json!({
        "id": 7, "req": "rename_session", "title": "my session",
    }));
    match &set[0] {
        Outbound::Legacy(value) => assert_eq!(value["title"], "my session"),
        other => panic!("unexpected: {other:?}"),
    }

    let clear = state.api_request_to_legacy(&json!({"id": 8, "req": "rename_session"}));
    match &clear[0] {
        Outbound::Legacy(value) => assert!(
            value.get("title").is_none(),
            "a cleared title must be absent, not empty: {value}"
        ),
        other => panic!("unexpected: {other:?}"),
    }
}

#[test]
fn a_rename_push_becomes_a_typed_event() {
    let mut state = state_with_session();
    let frames = state.legacy_event_to_api(&json!({
        "type": "session_renamed", "session_id": "s1",
        "title": "my session", "display_title": "my session",
    }));
    match &frames[0].event {
        ApiEvent::SessionRenamed {
            session_id,
            title,
            display_title,
        } => {
            assert_eq!(session_id, "s1");
            assert_eq!(title.as_deref(), Some("my session"));
            assert_eq!(display_title, "my session");
        }
        other => panic!("unexpected: {other:?}"),
    }
}

// Purpose: Check pre-attach routing, pipelining, ping behavior, foreign broadcasts and unknown frames.
// Invariants: Wrong-session requests stay local and unrelated broadcasts cannot replace the attached session.
// Outbound module/file tree:
// crates/jcode-harness-api-server/src/translate_tests/request_routing.rs
// ├── crates/jcode-harness-api-server/src/translate/events.rs
// ├── crates/jcode-harness-api-server/src/translate/requests.rs
// ├── crates/jcode-harness-api-server/src/translate_tests.rs
// ├── crates/jcode-harness-api/src/lib.rs
// └── external: serde_json [test]

use super::*;

/// The daemon answers a `ping` that arrives as the first frame on a connection
/// and then closes it, because it classifies ping as a one-shot lightweight
/// control request. Forwarding an unattached ping therefore destroys the
/// client's connection before it ever gets a session, which is the opposite of
/// what a liveness probe should do.
#[test]
fn ping_before_attach_is_answered_locally() {
    let mut state = BridgeState::default();
    let out = state.api_request_to_legacy(&json!({"req": "ping", "id": 4}));
    match out.as_slice() {
        [Outbound::Reply(frame)] => {
            assert_eq!(frame.reply_to, Some(4));
            assert_eq!(frame.event, ApiEvent::Pong);
        }
        other => panic!("ping must not reach the daemon before attach: {other:?}"),
    }
}

/// Once attached the connection is a normal session connection, so ping is a
/// genuine round trip and should measure the daemon, not the bridge.
#[test]
fn ping_after_attach_reaches_the_daemon() {
    let mut state = state_with_session();
    let out = state.api_request_to_legacy(&json!({"req": "ping", "id": 5}));
    match out.as_slice() {
        [Outbound::Legacy(value)] => assert_eq!(value["type"], "ping"),
        other => panic!("expected a forwarded ping: {other:?}"),
    }
}

/// The daemon closes the connection on a stateful request that arrives before
/// a subscribe. Forwarding one therefore does not just fail the request: it
/// destroys the client's whole connection, taking every other in-flight
/// request with it, and the SDK sees a bare EPIPE. Answer locally.
#[test]
fn stateful_requests_before_attach_are_refused_locally() {
    for req in [
        "send_message",
        "cancel",
        "soft_interrupt",
        "clear",
        "rewind",
        "get_history",
    ] {
        let mut state = BridgeState::default();
        let out = state.api_request_to_legacy(&json!({
            "req": req,
            "id": 7,
            "session_id": "session_does_not_exist",
        }));
        assert_eq!(out.len(), 1, "{req} should produce exactly one reply");
        let Outbound::Reply(frame) = &out[0] else {
            panic!("{req} was forwarded to the daemon, which will close the connection");
        };
        assert_eq!(frame.reply_to, Some(7));
        match &frame.event {
            ApiEvent::Error { code, message } => {
                assert_eq!(*code, ErrorCode::UnknownSession, "{req}");
                assert!(
                    message.contains("session_does_not_exist"),
                    "{req} error should name the session: {message}"
                );
            }
            other => panic!("{req} expected an error frame, got {other:?}"),
        }
    }
}

/// The legacy protocol has no session field, so a request naming a *different*
/// session than the attached one would be applied to the attached one. A
/// `clear` or `rewind` aimed at the wrong id would then destroy a transcript
/// the caller never named.
#[test]
fn requests_for_another_session_do_not_hit_the_attached_one() {
    let mut state = state_with_session();
    let out = state.api_request_to_legacy(&json!({
        "req": "clear",
        "id": 9,
        "session_id": "some_other_session",
    }));
    let Outbound::Reply(frame) = &out[0] else {
        panic!("clear for another session must not reach the daemon");
    };
    match &frame.event {
        ApiEvent::Error { code, message } => {
            assert_eq!(*code, ErrorCode::UnknownSession);
            assert!(message.contains("s1") && message.contains("some_other_session"));
        }
        other => panic!("expected an error frame, got {other:?}"),
    }
}

/// The guard must not break the normal path: the attached session's own id,
/// and an omitted id, both still reach the daemon.
#[test]
fn attached_requests_still_reach_the_daemon() {
    let mut state = state_with_session();
    let named = state.api_request_to_legacy(&json!({
        "req": "get_history", "id": 1, "session_id": "s1",
    }));
    assert!(matches!(named[0], Outbound::Legacy(_)), "explicit id");

    let bare = state.api_request_to_legacy(&json!({"req": "get_history", "id": 2}));
    assert!(matches!(bare[0], Outbound::Legacy(_)), "omitted id");
}

/// Reading around without attaching is the entire point of `peek_session` and
/// `list_sessions`, so the attach guard must leave them alone.
#[test]
fn browsing_requests_work_without_attaching() {
    let _home = ScopedJcodeHome::new("browsing-without-attach");
    let mut state = BridgeState::default();
    for req in ["list_sessions", "peek_session", "ping"] {
        let out = state.api_request_to_legacy(&json!({
            "req": req, "id": 1, "session_id": "whatever",
        }));
        let Outbound::Reply(frame) = &out[0] else {
            panic!("{req} should be answered locally");
        };
        assert!(
            !matches!(frame.event, ApiEvent::Error { .. }),
            "{req} must not be refused by the attach guard: {:?}",
            frame.event
        );
    }
}

/// A client may pipeline: `create_session` then `send_message` without
/// awaiting the attach. The subscribe is already on the wire, so the daemon
/// will have a session by the time the message lands. Refusing here would
/// break the SDK's own `run()` path.
#[test]
fn a_message_pipelined_behind_create_session_is_forwarded() {
    let mut state = BridgeState::default();
    state.api_request_to_legacy(&json!({"req": "create_session", "id": 1}));
    let out = state.api_request_to_legacy(&json!({
        "req": "send_message", "id": 2, "content": "hi",
    }));
    let Outbound::Legacy(value) = &out[0] else {
        panic!("a pipelined message must reach the daemon, not be refused");
    };
    assert_eq!(value["type"], "message");
}

/// Every capability request is stateful, so none may be forwarded before the
/// connection is attached: the daemon closes the connection on those.
#[test]
fn capability_requests_need_an_attached_session() {
    for (req, extra) in [
        ("list_models", json!({})),
        ("set_model", json!({"model": "x"})),
        ("set_reasoning_effort", json!({"effort": "high"})),
        ("compact", json!({})),
        ("rename_session", json!({})),
        ("rewind_undo", json!({})),
        ("cancel_soft_interrupts", json!({})),
        ("background_tool", json!({})),
    ] {
        let mut state = BridgeState::default();
        let mut request = json!({"id": 1, "req": req});
        for (key, value) in extra.as_object().unwrap() {
            request[key] = value.clone();
        }
        let out = state.api_request_to_legacy(&request);
        match &out[..] {
            [Outbound::Reply(frame)] => match &frame.event {
                ApiEvent::Error { code, .. } => assert_eq!(
                    *code,
                    ErrorCode::UnknownSession,
                    "{req} should report an unattached session"
                ),
                other => panic!("{req}: unexpected {other:?}"),
            },
            other => panic!("{req} reached the daemon unattached: {other:?}"),
        }
    }
}

#[test]
fn another_sessions_broadcast_does_not_replace_the_attachment() {
    let home = ScopedJcodeHome::new("other-session-broadcast");
    write_session_record(&home.path, "session_retriever_1_a", Path::new("/workspace"));
    let mut state = BridgeState::default();
    let attach = state.api_request_to_legacy(&json!({
        "id": 7,
        "req": "attach_session",
        "session_id": "session_retriever_1_a",
    }));
    let state_id = match &attach[1] {
        Outbound::Legacy(value) => value["id"].as_u64().expect("state request id"),
        other => panic!("unexpected attach output: {other:?}"),
    };
    state.legacy_event_to_api(&json!({
        "type": "state",
        "id": state_id,
        "session_id": "session_retriever_1_a",
    }));

    state.legacy_event_to_api(&json!({
        "type": "session",
        "session_id": "session_pawprint_2_b",
    }));

    assert!(matches!(
        state
            .api_request_to_legacy(&json!({
                "id": 8,
                "req": "send_message",
                "session_id": "session_retriever_1_a",
                "content": "still routed to the attached session",
            }))
            .as_slice(),
        [Outbound::Legacy(_)]
    ));
}

#[test]
fn another_sessions_state_does_not_replace_the_attachment() {
    let home = ScopedJcodeHome::new("other-session-state");
    write_session_record(&home.path, "session_retriever_1_a", Path::new("/workspace"));
    let mut state = BridgeState::default();
    let attach = state.api_request_to_legacy(&json!({
        "id": 7,
        "req": "attach_session",
        "session_id": "session_retriever_1_a",
    }));
    let state_id = match &attach[1] {
        Outbound::Legacy(value) => value["id"].as_u64().expect("state request id"),
        other => panic!("unexpected attach output: {other:?}"),
    };
    state.legacy_event_to_api(&json!({
        "type": "state",
        "id": state_id,
        "session_id": "session_retriever_1_a",
    }));

    state.legacy_event_to_api(&json!({
        "type": "state",
        "id": state_id + 100,
        "session_id": "session_pawprint_2_b",
    }));

    assert!(matches!(
        state
            .api_request_to_legacy(&json!({
                "id": 8,
                "req": "send_message",
                "session_id": "session_retriever_1_a",
                "content": "still routed to the attached session",
            }))
            .as_slice(),
        [Outbound::Legacy(_)]
    ));
}

#[test]
fn legacy_request_ids_are_unique_across_bridge_connections() {
    let home = ScopedJcodeHome::new("unique-legacy-request-ids");
    write_session_record(&home.path, "session_first", Path::new("/workspace/first"));
    write_session_record(&home.path, "session_second", Path::new("/workspace/second"));
    let mut first = BridgeState::default();
    let mut second = BridgeState::default();
    let first_attach = first.api_request_to_legacy(&json!({
        "id": 1,
        "req": "attach_session",
        "session_id": "session_first",
    }));
    let second_attach = second.api_request_to_legacy(&json!({
        "id": 1,
        "req": "attach_session",
        "session_id": "session_second",
    }));
    let request_id = |outbound: &[Outbound]| match &outbound[1] {
        Outbound::Legacy(value) => value["id"].as_u64().expect("state request id"),
        other => panic!("unexpected attach output: {other:?}"),
    };

    assert_ne!(request_id(&first_attach), request_id(&second_attach));
}

#[test]
fn colliding_state_id_for_another_target_does_not_complete_attach() {
    let home = ScopedJcodeHome::new("colliding-state-id");
    write_session_record(&home.path, "session_wanted", Path::new("/workspace"));
    let mut state = BridgeState::default();
    let attach = state.api_request_to_legacy(&json!({
        "id": 7,
        "req": "attach_session",
        "session_id": "session_wanted",
    }));
    let state_id = match &attach[1] {
        Outbound::Legacy(value) => value["id"].as_u64().expect("state request id"),
        other => panic!("unexpected attach output: {other:?}"),
    };

    assert!(
        state
            .legacy_event_to_api(&json!({
                "type": "state",
                "id": state_id,
                "session_id": "session_other",
            }))
            .is_empty()
    );
    assert!(state.session_id.is_none());
}

/// An ack for an ack-terminal control is still a plain request reply:
/// promoting those to acceptance would wiggle a message that nobody sent.
#[test]
fn acking_an_unrelated_request_stays_a_reply() {
    let mut state = state_with_session();
    let out = state.api_request_to_legacy(&json!({"req": "cancel", "id": 9, "session_id": "s1"}));
    let Outbound::Legacy(cancel) = &out[0] else {
        panic!("expected legacy outbound");
    };
    let legacy_id = cancel["id"].as_u64().unwrap();
    let frames = state.legacy_event_to_api(&json!({"type": "ack", "id": legacy_id}));
    assert_eq!(frames[0].reply_to, Some(9));
    assert!(matches!(&frames[0].event, ApiEvent::Ok));
}

#[test]
fn ping_pong_roundtrip() {
    let mut state = state_with_session();
    let out = state.api_request_to_legacy(&json!({"req": "ping", "id": 9}));
    let Outbound::Legacy(ping) = &out[0] else {
        panic!("expected legacy outbound");
    };
    let legacy_id = ping["id"].as_u64().unwrap();
    let frames = state.legacy_event_to_api(&json!({"type": "pong", "id": legacy_id}));
    assert_eq!(frames[0].reply_to, Some(9));
    assert!(matches!(frames[0].event, ApiEvent::Pong));
}

#[test]
fn history_reply_is_mapped() {
    let mut state = state_with_session();
    let out = state.api_request_to_legacy(&json!({"req": "get_history", "id": 4}));
    let Outbound::Legacy(get) = &out[0] else {
        panic!("expected legacy outbound");
    };
    let legacy_id = get["id"].as_u64().unwrap();
    let frames = state.legacy_event_to_api(&json!({
        "type": "history",
        "id": legacy_id,
        "session_id": "s1",
        "messages": [{"role": "user", "content": "hi"}],
    }));
    match &frames[0].event {
        ApiEvent::History { messages, .. } => {
            assert_eq!(messages.len(), 1);
            assert_eq!(messages[0].role, "user");
        }
        other => panic!("unexpected: {other:?}"),
    }
}

#[test]
fn unknown_legacy_events_are_dropped() {
    let mut state = state_with_session();
    let frames = state.legacy_event_to_api(&json!({"type": "swarm_event", "data": {}}));
    assert!(frames.is_empty());
}

#[test]
fn unknown_api_request_gets_error_reply() {
    let mut state = BridgeState::default();
    let out = state.api_request_to_legacy(&json!({"req": "frobnicate", "id": 3}));
    let Outbound::Reply(frame) = &out[0] else {
        panic!("expected direct reply");
    };
    assert_eq!(frame.reply_to, Some(3));
    assert!(matches!(
        frame.event,
        ApiEvent::Error {
            code: ErrorCode::UnknownRequest,
            ..
        }
    ));
}

#[test]
fn error_routes_to_pending_request() {
    let mut state = state_with_session();
    let out = state.api_request_to_legacy(&json!({"req": "clear", "id": 7}));
    let Outbound::Legacy(clear) = &out[0] else {
        panic!("expected legacy outbound");
    };
    let legacy_id = clear["id"].as_u64().unwrap();
    let frames =
        state.legacy_event_to_api(&json!({"type": "error", "id": legacy_id, "message": "nope"}));
    assert_eq!(frames[0].reply_to, Some(7));
}

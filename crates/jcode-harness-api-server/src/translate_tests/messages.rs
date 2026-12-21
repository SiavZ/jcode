// Purpose: Exercise message acceptance, soft interrupt IDs, background tools and context-only persistence.
// Invariants: Interrupts preserve the original message correlation and context replies can arrive out of order.
// Outbound module/file tree:
// crates/jcode-harness-api-server/src/translate_tests/messages.rs
// ├── crates/jcode-harness-api-server/src/translate/events.rs
// ├── crates/jcode-harness-api-server/src/translate/requests.rs
// ├── crates/jcode-harness-api-server/src/translate_tests.rs
// ├── crates/jcode-harness-api/src/lib.rs
// └── external: serde_json [test]

use super::*;

#[test]
fn send_message_then_done_becomes_turn_done() {
    let mut state = state_with_session();
    let out = state.api_request_to_legacy(
        &json!({"req": "send_message", "id": 2, "session_id": "s1", "content": "hi"}),
    );
    let Outbound::Legacy(message) = &out[0] else {
        panic!("expected legacy outbound");
    };
    assert_eq!(message["type"], "message");
    let legacy_id = message["id"].as_u64().unwrap();

    let deltas = state.legacy_event_to_api(&json!({"type": "text_delta", "text": "yo"}));
    assert!(matches!(
        &deltas[0].event,
        ApiEvent::TextDelta { session_id, text, .. } if session_id == "s1" && text == "yo"
    ));

    let done = state.legacy_event_to_api(&json!({"type": "done", "id": legacy_id}));
    assert!(matches!(
        &done[1].event,
        ApiEvent::TurnDone { session_id, .. } if session_id == "s1"
    ));
    assert!(matches!(&done[0].event, ApiEvent::TextDone { .. }));
}

#[test]
fn peer_user_message_streams_once_on_the_observing_attachment() {
    let content = "  question from another window\n世界  ";
    let peer = json!({"type":"peer_user_message", "content":content});
    for scoped in [false, true] {
        let mut state = state_with_session();
        let identity = json!({"runtime_generation":"runtime", "turn_id":1});
        if scoped {
            state.legacy_event_to_api(&json!({"type":"turn_started", "identity":identity}));
        }
        // Broadcast lifecycle notifications do not identify this attachment.
        state.legacy_event_to_api(&json!({"type":"session", "session_id":"elsewhere"}));
        assert_eq!(
            state.legacy_event_to_api(&peer),
            [ServerFrame::event(ApiEvent::PeerUserMessage {
                session_id: "s1".into(),
                content: content.into(),
            })]
        );
        // Even a peer turn with no model text can finish normally.
        let mut done = json!({"type":"done", "id":42});
        if scoped {
            done = json!({"type":"turn_event", "identity":identity, "event":done});
        }
        assert!(matches!(
            state.legacy_event_to_api(&done).as_slice(),
            [ServerFrame { event: ApiEvent::TurnDone { session_id, .. }, .. }] if session_id == "s1"
        ));
        assert!(state.legacy_event_to_api(&done).is_empty());
    }
}

#[test]
fn peer_user_message_requires_content_and_an_unambiguous_attachment() {
    let peer = json!({"type":"peer_user_message", "content":"hello"});
    assert!(BridgeState::default().legacy_event_to_api(&peer).is_empty());
    let mut state = state_with_session();
    for content in [Value::Null, json!(42), json!(" \n")] {
        let invalid = json!({"type":"peer_user_message", "content":content});
        assert!(state.legacy_event_to_api(&invalid).is_empty());
    }
    state.api_request_to_legacy(&json!({"req":"attach_session", "session_id":"s2", "id":3}));
    assert!(state.legacy_event_to_api(&peer).is_empty());
    assert!(!state.observed_turn_active);
}

/// The daemon acking the in-flight message is the only signal that the agent
/// took delivery, so it must surface as its own event rather than being
/// swallowed as a bookkeeping ack. A client that shows "sent" until the first
/// token of the reply is showing a lie for as long as the model thinks.
#[test]
fn acking_the_pending_message_reports_acceptance() {
    let mut state = state_with_session();
    let out = state.api_request_to_legacy(
        &json!({"req": "send_message", "id": 2, "session_id": "s1", "content": "hi"}),
    );
    // Neither sending nor acknowledging a local prompt should echo it as a peer message.
    let legacy_id = legacy_out(&out)["id"].as_u64().unwrap();
    let accepted = state.legacy_event_to_api(&json!({"type": "ack", "id": legacy_id}));
    assert_eq!(
        accepted,
        [ServerFrame::event(ApiEvent::MessageAccepted {
            session_id: "s1".into(),
        })]
    );
    // The turn must still end normally: the acceptance event must not consume
    // the pending id the `done` boundary depends on.
    let done = state.legacy_event_to_api(&json!({"type": "done", "id": legacy_id}));
    assert!(matches!(&done[0].event, ApiEvent::TurnDone { .. }));
}

#[test]
fn video_attachments_survive_translation_and_keep_pending_message_correlation() {
    let mut state = state_with_session();
    let images = json!([["image/png", "aW1hZ2U="], ["video/webm", "GkXfow=="]]);
    let normal = state.api_request_to_legacy(&json!({
        "req": "send_message", "id": 2, "session_id": "s1", "content": "first",
        "images": images
    }));
    let normal = legacy_out(&normal);
    let normal_id = normal["id"].as_u64().unwrap();
    assert_eq!(normal["images"], images);

    let interrupt = state.api_request_to_legacy(&json!({
        "req": "soft_interrupt", "id": 3, "session_id": "s1", "content": "look",
        "images": images, "urgent": true
    }));
    let interrupt = legacy_out(&interrupt);
    assert_eq!(interrupt["type"], "soft_interrupt");
    assert_eq!(interrupt["images"], images);
    let interrupt_id = interrupt["id"].as_u64().unwrap();

    let interrupt_ack = state.legacy_event_to_api(&json!({"type": "ack", "id": interrupt_id}));
    assert_eq!(interrupt_ack.len(), 1);
    assert_eq!(interrupt_ack[0].reply_to, Some(3));
    assert!(matches!(interrupt_ack[0].event, ApiEvent::Ok));

    let accepted = state.legacy_event_to_api(&json!({"type": "ack", "id": normal_id}));
    assert!(matches!(
        &accepted[0].event,
        ApiEvent::MessageAccepted { session_id } if session_id == "s1"
    ));
    let done = state.legacy_event_to_api(&json!({"type": "done", "id": normal_id}));
    assert!(matches!(&done[0].event, ApiEvent::TurnDone { .. }));
}

#[test]
fn idle_soft_interrupt_done_becomes_turn_done() {
    let mut state = state_with_session();
    let interrupt = state.api_request_to_legacy(&json!({
        "req": "soft_interrupt", "id": 3, "session_id": "s1", "content": "start"
    }));
    let Outbound::Legacy(interrupt) = &interrupt[0] else {
        panic!("expected legacy soft interrupt");
    };
    let interrupt_id = interrupt["id"].as_u64().unwrap();

    let done = state.legacy_event_to_api(&json!({"type": "done", "id": interrupt_id}));
    assert!(matches!(
        &done[0].event,
        ApiEvent::TurnDone { session_id, .. } if session_id == "s1"
    ));
}

fn ids_state() -> BridgeState {
    BridgeState {
        session_id: Some("s1".into()),
        soft_interrupt_ids_supported: true,
        ..Default::default()
    }
}

#[test]
fn soft_interrupt_forwards_client_id() {
    let mut state = ids_state();
    let out = state.api_request_to_legacy(&json!({
        "req": "soft_interrupt", "id": 3, "session_id": "s1",
        "content": "steer", "client_id": "f1"
    }));
    let legacy = legacy_out(&out);
    assert_eq!(legacy["type"], "soft_interrupt");
    assert_eq!(legacy["client_id"], "f1");

    let mut state = ids_state();
    let out = state.api_request_to_legacy(&json!({
        "req": "soft_interrupt", "id": 4, "session_id": "s1", "content": "plain"
    }));
    assert!(legacy_out(&out).get("client_id").is_none());
}

#[test]
fn soft_interrupt_injected_closes_open_text_and_carries_ids() {
    let mut state = ids_state();
    state.legacy_event_to_api(&json!({"type": "text_delta", "text": "working on it"}));
    let frames = state.legacy_event_to_api(&json!({
        "type": "soft_interrupt_injected",
        "content": "first\n\nsecond",
        "point": "D",
        "client_ids": ["f1", "f2"],
    }));
    assert_eq!(frames.len(), 2, "{frames:?}");
    assert!(matches!(frames[0].event, ApiEvent::TextDone { .. }));
    assert_eq!(
        frames[1].event,
        ApiEvent::SoftInterruptInjected {
            session_id: "s1".into(),
            content: Some("first\n\nsecond".into()),
            client_ids: vec!["f1".into(), "f2".into()],
            point: "D".into(),
            tools_skipped: None,
            display_role: None,
        }
    );

    // Daemon-originated injections are forwarded too, with no ids.
    let frames = state.legacy_event_to_api(&json!({
        "type": "soft_interrupt_injected",
        "content": "[Background Task Completed]",
        "display_role": "background_task",
        "point": "B",
    }));
    assert!(matches!(
        &frames[..],
        [frame] if matches!(&frame.event, ApiEvent::SoftInterruptInjected {
            client_ids, display_role: Some(role), content: None, point, ..
        } if client_ids.is_empty() && role == "background_task" && point == "B")
    ));
}

#[test]
fn only_confirmed_human_injections_expose_steering_text() {
    let prompt = json!({"type":"soft_interrupt_injected", "point":"D", "content":"again"});
    let mut state = ids_state();
    let mut delivered = |value: &Value| {
        let frames = state.legacy_event_to_api(value);
        let ApiEvent::SoftInterruptInjected { content, .. } = &frames.last().unwrap().event else {
            panic!()
        };
        content.clone()
    };
    assert_eq!(delivered(&prompt).as_deref(), Some("again"));
    assert_eq!(
        delivered(
            &json!({"type":"soft_interrupt_injected", "content":"<system-reminder>hidden</system-reminder>"})
        ),
        None
    );
    for role in ["system", "background_task", "file_activity", "unknown"] {
        assert_eq!(
            delivered(
                &json!({"type":"soft_interrupt_injected", "content":"hidden", "client_ids":["tui-10"], "display_role":role})
            ),
            None
        );
    }
    state.api_request_to_legacy(&json!({"req":"attach_session", "id":4, "session_id":"other"}));
    assert!(matches!(
        &state.legacy_event_to_api(&prompt)[0].event,
        ApiEvent::SoftInterruptInjected { content: None, .. }
    ));
}

#[test]
fn cancel_soft_interrupts_by_id_waits_for_the_exact_result() {
    let mut state = ids_state();
    let out = state.api_request_to_legacy(&json!({
        "req": "cancel_soft_interrupts", "id": 9, "session_id": "s1",
        "client_ids": ["f1", "f2"]
    }));
    let legacy = legacy_out(&out);
    assert_eq!(legacy["client_ids"], json!(["f1", "f2"]));
    let legacy_id = legacy["id"].as_u64().unwrap();

    assert!(
        state
            .legacy_event_to_api(&json!({"type": "ack", "id": legacy_id}))
            .is_empty(),
        "the early ack is not the answer"
    );
    let frames = state.legacy_event_to_api(&json!({
        "type": "soft_interrupts_cancelled", "id": legacy_id,
        "cancelled": ["f2"], "not_queued": ["f1"]
    }));
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0].reply_to, Some(9));
    assert_eq!(
        frames[0].event,
        ApiEvent::SoftInterruptsCancelled {
            cancelled: vec!["f2".into()],
            not_queued: vec!["f1".into()],
        }
    );
}

#[test]
fn cancel_soft_interrupts_without_ids_keeps_legacy_behavior() {
    let mut state = ids_state();
    let out = state.api_request_to_legacy(&json!({
        "req": "cancel_soft_interrupts", "id": 9, "session_id": "s1"
    }));
    let legacy = legacy_out(&out);
    assert!(legacy.get("client_ids").is_none());
    let id = legacy["id"].as_u64().unwrap();
    let frames = state.legacy_event_to_api(&json!({"type": "ack", "id": id}));
    assert!(matches!(&frames[..], [f] if f.reply_to == Some(9) && f.event == ApiEvent::Ok));
}

#[test]
fn filtered_cancel_is_refused_by_an_old_daemon_instead_of_clearing_everything() {
    let mut state = state_with_session();
    let out = state.api_request_to_legacy(&json!({
        "req": "cancel_soft_interrupts", "id": 9, "session_id": "s1", "client_ids": ["f1"]
    }));
    assert!(matches!(
        &out[..],
        [Outbound::Reply(frame)] if matches!(frame.event, ApiEvent::Error { code: ErrorCode::UnknownRequest, .. })
    ));

    let mut state = ids_state();
    let out = state.api_request_to_legacy(&json!({
        "req": "cancel_soft_interrupts", "id": 9, "session_id": "s1", "client_ids": "f1"
    }));
    assert!(matches!(
        &out[..],
        [Outbound::Reply(frame)] if matches!(frame.event, ApiEvent::Error { code: ErrorCode::InvalidRequest, .. })
    ));
}

#[test]
fn background_tool_reports_what_moved() {
    let mut state = ids_state();
    let out = state.api_request_to_legacy(&json!({
        "req": "background_tool", "id": 5, "session_id": "s1"
    }));
    let id = legacy_out(&out)["id"].as_u64().unwrap();
    assert!(
        state
            .legacy_event_to_api(&json!({"type": "ack", "id": id}))
            .is_empty()
    );
    let frames = state.legacy_event_to_api(&json!({
        "type": "background_tool_result", "id": id, "moved": true,
        "tool_call_id": "call_1", "tool_name": "bash"
    }));
    assert_eq!(frames[0].reply_to, Some(5));
    assert_eq!(
        frames[0].event,
        ApiEvent::BackgroundToolResult {
            moved: true,
            tool_call_id: Some("call_1".into()),
            tool_name: Some("bash".into()),
        }
    );

    // Against an older daemon the plain ack still answers.
    let mut state = state_with_session();
    let out = state.api_request_to_legacy(&json!({
        "req": "background_tool", "id": 6, "session_id": "s1"
    }));
    let id = legacy_out(&out)["id"].as_u64().unwrap();
    let frames = state.legacy_event_to_api(&json!({"type": "ack", "id": id}));
    assert!(matches!(&frames[..], [f] if f.reply_to == Some(6) && f.event == ApiEvent::Ok));
}

#[test]
fn turn_done_reports_interrupts_left_in_the_queue() {
    let mut state = ids_state();
    let out = state.api_request_to_legacy(&json!({
        "req": "send_message", "id": 1, "session_id": "s1", "content": "go"
    }));
    let id = legacy_out(&out)["id"].as_u64().unwrap();
    state.legacy_event_to_api(&json!({"type": "ack", "id": id}));
    assert!(
        state
            .legacy_event_to_api(&json!({"type": "soft_interrupt_queue", "pending": 2}))
            .is_empty()
    );
    let frames = state.legacy_event_to_api(&json!({"type": "done", "id": id}));
    assert!(matches!(
        frames.last().map(|f| &f.event),
        Some(ApiEvent::TurnDone {
            pending_soft_interrupts: Some(2),
            ..
        })
    ));

    // The count belongs to that turn only.
    let out = state.api_request_to_legacy(&json!({
        "req": "send_message", "id": 2, "session_id": "s1", "content": "again"
    }));
    let id = legacy_out(&out)["id"].as_u64().unwrap();
    let frames = state.legacy_event_to_api(&json!({"type": "done", "id": id}));
    assert!(matches!(
        frames.last().map(|f| &f.event),
        Some(ApiEvent::TurnDone {
            pending_soft_interrupts: None,
            ..
        })
    ));
}

#[test]
fn context_only_message_waits_for_persistence_event_and_replies_ok() {
    let mut state = state_with_session();
    let out = state.api_request_to_legacy(&json!({
        "req": "send_message", "id": 27, "session_id": "s1",
        "content": "context", "no_reply": true
    }));
    let Outbound::Legacy(message) = &out[0] else {
        panic!("expected legacy outbound");
    };
    assert_eq!(message["type"], "message");
    assert_eq!(message["no_reply"], true);
    let legacy_id = message["id"].as_u64().unwrap();

    assert!(
        state
            .legacy_event_to_api(&json!({"type": "ack", "id": legacy_id}))
            .is_empty(),
        "the daemon's early ack does not prove persistence"
    );
    let frames =
        state.legacy_event_to_api(&json!({"type": "context_message_added", "id": legacy_id}));
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0].reply_to, Some(27));
    assert!(matches!(frames[0].event, ApiEvent::Ok));
    assert!(
        state
            .legacy_event_to_api(&json!({"type": "done", "id": legacy_id}))
            .is_empty(),
        "context-only messages never create turn boundaries"
    );
}

#[test]
fn pipelined_context_only_messages_reply_independently_in_reverse_order() {
    for fail_second in [false, true] {
        let mut state = state_with_session();
        state.observed_turn_active = true;
        let [first, second] = [27, 28].map(|id| {
            let actions = state.api_request_to_legacy(&json!({
                "req":"send_message", "id":id, "session_id":"s1",
                "content":"context", "no_reply":true
            }));
            let Outbound::Legacy(message) = &actions[0] else {
                panic!("expected legacy outbound");
            };
            message["id"].clone()
        });
        let (terminal, expected) = if fail_second {
            (
                json!({"type":"error","id":second,"message":"save failed"}),
                ApiEvent::Error {
                    code: ErrorCode::Internal,
                    message: "save failed".into(),
                },
            )
        } else {
            (
                json!({"type":"context_message_added","id":second}),
                ApiEvent::Ok,
            )
        };
        assert_eq!(
            state.legacy_event_to_api(&terminal),
            vec![ServerFrame::reply(28, expected)]
        );
        assert_eq!(
            state.legacy_event_to_api(&json!({"type":"context_message_added","id":first})),
            vec![ServerFrame::reply(27, ApiEvent::Ok)]
        );
        assert!(state.pending_simple.is_empty());
        assert!(state.observed_turn_active);
    }
}

#[test]
fn context_only_message_error_is_correlated_to_the_request() {
    let mut state = state_with_session();
    let out = state.api_request_to_legacy(&json!({
        "req": "send_message", "id": 28, "session_id": "s1",
        "content": "context", "no_reply": true
    }));
    let Outbound::Legacy(message) = &out[0] else {
        panic!("expected legacy outbound");
    };
    let legacy_id = message["id"].as_u64().unwrap();
    let frames = state
        .legacy_event_to_api(&json!({"type": "error", "id": legacy_id, "message": "save failed"}));
    assert_eq!(frames[0].reply_to, Some(28));
    assert!(matches!(
        &frames[0].event,
        ApiEvent::Error { message, .. } if message == "save failed"
    ));
    assert!(
        state
            .legacy_event_to_api(&json!({"type": "context_message_added", "id": legacy_id}))
            .is_empty()
    );
}

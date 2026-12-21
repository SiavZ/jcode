// Purpose: Pin versioned frame shapes, checkpoint and interrupt compatibility, request round trips and client hello.
// Invariants: Accept legacy defaults and unknown fields and keep opt-in request data absent unless supplied.
// Outbound module/file tree:
// crates/jcode-harness-api/src/harness_api_tests/schema_snapshot.rs
// ├── crates/jcode-harness-api/src/client.rs
// ├── crates/jcode-harness-api/src/events.rs
// ├── crates/jcode-harness-api/src/harness_api_tests/sdk_parity.rs
// ├── crates/jcode-harness-api/src/harness_api_tests/session_frames.rs
// ├── crates/jcode-harness-api/src/lib.rs
// ├── crates/jcode-harness-api/src/requests.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-todo-policy/src/lib.rs
// ├── external: serde_json [test]
// └── external: std [test]
//! Schema snapshot tests: fail if the wire shape changes accidentally.

use crate::*;

#[test]
fn rewind_checkpoint_frames_roundtrip() {
    for request in [
        ApiRequest::ListRewindCheckpoints {
            session_id: "s1".into(),
        },
        ApiRequest::RewindCheckpoint {
            session_id: "s1".into(),
            checkpoint_id: "checkpoint-1".into(),
            mode: RewindMode::ConversationAndFiles,
        },
    ] {
        let frame = ClientFrame::new(17, request);
        let wire = serde_json::to_value(&frame).unwrap();
        assert_eq!(serde_json::from_value::<ClientFrame>(wire).unwrap(), frame);
    }
    for event in [
        ApiEvent::RewindCheckpoints {
            session_id: "s1".into(),
            checkpoints: vec![RewindCheckpoint {
                target_kind: Default::default(),
                id: "checkpoint-1".into(),
                message_index: 2,
                prompt: "fix it".into(),
                timestamp: None,
                can_restore_files: true,
                changed_file_count: 1,
            }],
        },
        ApiEvent::RewindComplete {
            session_id: "s1".into(),
            result: RewindResult {
                target_kind: Default::default(),
                mode: RewindMode::FilesOnly,
                prompt: "fix it".into(),
                removed_messages: 0,
                restored_files: 1,
                skipped_files: vec!["changed.rs".into()],
                images: Vec::new(),
            },
        },
    ] {
        let frame = ServerFrame::reply(17, event);
        let wire = serde_json::to_value(&frame).unwrap();
        assert_eq!(serde_json::from_value::<ServerFrame>(wire).unwrap(), frame);
    }
}

#[test]
fn create_session_system_prompt_roundtrip_and_legacy_default() {
    let legacy = serde_json::json!({"req": "create_session"});
    let decoded: ApiRequest = serde_json::from_value(legacy.clone()).unwrap();
    assert_eq!(serde_json::to_value(decoded).unwrap(), legacy);
    for prompt in ["Custom system instructions\nwith unicode: 世界", ""] {
        let request = ApiRequest::CreateSession {
            working_dir: None,
            system_prompt: Some(prompt.into()),
            tool_allowlist: None,
            read_only: false,
        };
        let wire = serde_json::to_value(&request).unwrap();
        assert_eq!(wire["system_prompt"], prompt);
        assert_eq!(serde_json::from_value::<ApiRequest>(wire).unwrap(), request);
    }
}

#[test]
fn rewind_target_kind_frames_preserve_legacy_wire_shape() {
    for target_kind in [None, Some("assistant_message")] {
        let mut checkpoint = serde_json::json!({
            "id": "cp1", "message_index": 2, "prompt": "selected message",
            "can_restore_files": true, "changed_file_count": 1
        });
        let mut result = serde_json::json!({
            "mode": "conversation_only", "prompt": "", "removed_messages": 2,
            "restored_files": 0, "images": [["image/png", "aW1hZ2U="]]
        });
        if let Some(kind) = target_kind {
            checkpoint["target_kind"] = kind.into();
            result["target_kind"] = kind.into();
        }
        let expected_kind = if target_kind.is_some() {
            RewindTargetKind::AssistantMessage
        } else {
            RewindTargetKind::UserPrompt
        };
        for wire in [
            serde_json::json!({"v": 1, "reply_to": 41, "ev": "rewind_checkpoints", "session_id": "s1", "checkpoints": [checkpoint]}),
            serde_json::json!({"v": 1, "reply_to": 42, "ev": "rewind_complete", "session_id": "s1", "result": result}),
        ] {
            let decoded: ServerFrame = serde_json::from_value(wire.clone()).unwrap();
            match &decoded.event {
                ApiEvent::RewindCheckpoints { checkpoints, .. } => {
                    assert_eq!(checkpoints[0].target_kind, expected_kind);
                }
                ApiEvent::RewindComplete { result, .. } => {
                    assert_eq!(result.target_kind, expected_kind);
                    assert_eq!(result.images, vec![("image/png".into(), "aW1hZ2U=".into())]);
                }
                other => panic!("unexpected rewind event: {other:?}"),
            }
            assert_eq!(serde_json::to_value(decoded).unwrap(), wire);
        }
    }
}

#[test]
fn token_usage_preserves_cache_creation_and_accepts_legacy_frames() {
    let legacy = r#"{"v":1,"ev":"token_usage","session_id":"s1","input":10,"output":5,"cache_read_input":2}"#;
    let legacy_frame: ServerFrame = serde_json::from_str(legacy).unwrap();
    assert!(matches!(
        &legacy_frame.event,
        ApiEvent::TokenUsage {
            prompt_tokens: None,
            cache_creation_input: None,
            cache_write_ttls: None,
            pricing: None,
            ..
        }
    ));
    assert_eq!(serde_json::to_string(&legacy_frame).unwrap(), legacy);

    for cache_creation_input in [Some(0), Some(42)] {
        let frame = ServerFrame::event(ApiEvent::TokenUsage {
            session_id: "s1".into(),
            input: 10,
            output: 5,
            prompt_tokens: None,
            cache_read_input: Some(2),
            cache_creation_input,
            cache_write_ttls: None,
            pricing: None,
            effective_budget: None,
        });
        let wire = serde_json::to_value(&frame).unwrap();
        assert_eq!(wire["cache_creation_input"], cache_creation_input.unwrap());
        assert!(wire.get("cache_write_ttls").is_none());
        let decoded: ServerFrame = serde_json::from_value(wire).unwrap();
        assert_eq!(decoded.event, frame.event);
    }
}

#[test]
fn token_usage_roundtrips_price_coverage_and_lossless_decimal_nanos() {
    use UsagePricingStatus::{Metered, Partial, Unpriced};
    use serde_json::json;

    for (pricing, expected) in [
        (json!({"status":"partial"}), Partial),
        (json!({"status":"unpriced"}), Unpriced),
        (
            json!({"status":"metered","nanos":"0"}),
            Metered { nanos: 0 },
        ),
        (
            json!({"status":"metered","nanos":"18446744073709551615"}),
            Metered { nanos: u64::MAX },
        ),
    ] {
        let wire = json!({"v":1, "ev":"token_usage", "session_id":"s1",
            "input":0, "output":0, "prompt_tokens":0, "pricing":pricing});
        let frame: ServerFrame = serde_json::from_value(wire.clone()).unwrap();
        assert!(matches!(
            frame.event,
            ApiEvent::TokenUsage { pricing: Some(status), .. } if status == expected
        ));
        assert_eq!(serde_json::to_value(frame).unwrap(), wire);
    }
}

#[test]
fn token_usage_roundtrips_cache_write_ttls_without_changing_the_total() {
    let wire = serde_json::json!({
        "v": 1, "ev": "token_usage", "session_id": "s1", "input": 10, "output": 5,
        "cache_creation_input": 42, "cache_write_ttls": {"five_minutes": 0, "one_hour": 42}
    });
    let frame: ServerFrame = serde_json::from_value(wire.clone()).unwrap();
    assert_eq!(serde_json::to_value(frame).unwrap(), wire);
}

#[test]
fn client_frame_wire_shape() {
    let frame = ClientFrame::new(
        7,
        ApiRequest::SendMessage {
            session_id: "s1".into(),
            content: "hi".into(),
            images: vec![],
            system_reminder: None,
            no_reply: false,
        },
    );
    let json = serde_json::to_string(&frame).unwrap();
    assert_eq!(
        json,
        r#"{"v":1,"id":7,"req":"send_message","session_id":"s1","content":"hi"}"#
    );
}

#[test]
fn peer_user_message_is_a_session_stream_event() {
    let frame = ServerFrame::event(ApiEvent::PeerUserMessage {
        session_id: "s1".into(),
        content: "hello\n世界".into(),
    });
    let wire = r#"{"v":1,"ev":"peer_user_message","session_id":"s1","content":"hello\n世界"}"#;
    assert_eq!(serde_json::to_string(&frame).unwrap(), wire);
    assert_eq!(serde_json::from_str::<ServerFrame>(wire).unwrap(), frame);
}

#[test]
fn send_message_no_reply_wire_shape_and_legacy_default() {
    let frame = ClientFrame::new(
        8,
        ApiRequest::SendMessage {
            session_id: "s1".into(),
            content: "context".into(),
            images: vec![],
            system_reminder: None,
            no_reply: true,
        },
    );
    let json = serde_json::to_string(&frame).unwrap();
    assert_eq!(
        json,
        r#"{"v":1,"id":8,"req":"send_message","session_id":"s1","content":"context","no_reply":true}"#
    );

    let legacy: ClientFrame = serde_json::from_str(
        r#"{"v":1,"id":9,"req":"send_message","session_id":"s1","content":"old","images":[]}"#,
    )
    .unwrap();
    assert!(matches!(
        legacy.request,
        ApiRequest::SendMessage {
            system_reminder: None,
            no_reply: false,
            ..
        }
    ));
}

#[test]
fn soft_interrupt_images_wire_shape_and_legacy_default() {
    let frame = ClientFrame::new(
        10,
        ApiRequest::SoftInterrupt {
            session_id: "s1".into(),
            content: "look".into(),
            images: vec![("image/png".into(), "aW1hZ2U=".into())],
            urgent: true,
            client_id: None,
        },
    );
    assert_eq!(
        serde_json::to_string(&frame).unwrap(),
        r#"{"v":1,"id":10,"req":"soft_interrupt","session_id":"s1","content":"look","images":[["image/png","aW1hZ2U="]],"urgent":true}"#
    );

    let legacy: ClientFrame = serde_json::from_str(
        r#"{"v":1,"id":11,"req":"soft_interrupt","session_id":"s1","content":"old"}"#,
    )
    .unwrap();
    assert!(matches!(
        legacy.request,
        ApiRequest::SoftInterrupt {
            images,
            urgent: false,
            ..
        } if images.is_empty()
    ));
}

#[test]
fn soft_interrupt_ids_requests_and_events_wire_shape() {
    let frame = ClientFrame::new(
        12,
        ApiRequest::SoftInterrupt {
            session_id: "s1".into(),
            content: "steer".into(),
            images: vec![],
            urgent: false,
            client_id: Some("f1".into()),
        },
    );
    assert_eq!(
        serde_json::to_string(&frame).unwrap(),
        r#"{"v":1,"id":12,"req":"soft_interrupt","session_id":"s1","content":"steer","urgent":false,"client_id":"f1"}"#
    );

    // Unfiltered cancel keeps the legacy shape; the filter is additive.
    let all: ClientFrame =
        serde_json::from_str(r#"{"v":1,"id":13,"req":"cancel_soft_interrupts","session_id":"s1"}"#)
            .unwrap();
    assert_eq!(
        all.request,
        ApiRequest::CancelSoftInterrupts {
            session_id: "s1".into(),
            client_ids: None
        }
    );
    let some = ClientFrame::new(
        14,
        ApiRequest::CancelSoftInterrupts {
            session_id: "s1".into(),
            client_ids: Some(vec!["f1".into()]),
        },
    );
    assert_eq!(
        serde_json::to_string(&some).unwrap(),
        r#"{"v":1,"id":14,"req":"cancel_soft_interrupts","session_id":"s1","client_ids":["f1"]}"#
    );

    let injected = ServerFrame::event(ApiEvent::SoftInterruptInjected {
        session_id: "s1".into(),
        content: None,
        client_ids: vec!["f1".into(), "f2".into()],
        point: "D".into(),
        tools_skipped: None,
        display_role: None,
    });
    let legacy = r#"{"v":1,"ev":"soft_interrupt_injected","session_id":"s1","client_ids":["f1","f2"],"point":"D"}"#;
    assert_eq!(serde_json::to_string(&injected).unwrap(), legacy);
    assert_eq!(
        serde_json::from_str::<ServerFrame>(legacy).unwrap(),
        injected
    );

    let cancelled = ServerFrame::reply(
        14,
        ApiEvent::SoftInterruptsCancelled {
            cancelled: vec!["f1".into()],
            not_queued: vec![],
        },
    );
    assert_eq!(
        serde_json::to_string(&cancelled).unwrap(),
        r#"{"v":1,"reply_to":14,"ev":"soft_interrupts_cancelled","cancelled":["f1"],"not_queued":[]}"#
    );

    let moved = ServerFrame::reply(
        15,
        ApiEvent::BackgroundToolResult {
            moved: true,
            tool_call_id: Some("call_1".into()),
            tool_name: Some("bash".into()),
        },
    );
    assert_eq!(
        serde_json::to_string(&moved).unwrap(),
        r#"{"v":1,"reply_to":15,"ev":"background_tool_result","moved":true,"tool_call_id":"call_1","tool_name":"bash"}"#
    );

    // A turn with nothing left queued keeps the legacy `turn_done` shape.
    let done = ServerFrame::event(ApiEvent::TurnDone {
        session_id: "s1".into(),
        success: None,
        stop_reason: None,
        pending_soft_interrupts: None,
    });
    assert_eq!(
        serde_json::to_string(&done).unwrap(),
        r#"{"v":1,"ev":"turn_done","session_id":"s1"}"#
    );
}

#[test]
fn server_frame_wire_shape() {
    let frame = ServerFrame::reply(
        3,
        ApiEvent::HelloOk {
            version: 1,
            server: "jcode/0.55.1".into(),
            capabilities: vec![],
        },
    );
    let json = serde_json::to_string(&frame).unwrap();
    assert_eq!(
        json,
        r#"{"v":1,"reply_to":3,"ev":"hello_ok","version":1,"server":"jcode/0.55.1"}"#
    );
}

#[test]
fn unknown_event_kind_is_skippable() {
    let json = r#"{"v":1,"ev":"some_future_event","payload":123}"#;
    let frame: ServerFrame = serde_json::from_str(json).unwrap();
    assert_eq!(frame.event, ApiEvent::Unknown);
}

#[test]
fn unknown_fields_are_ignored() {
    let json = r#"{"v":1,"ev":"turn_done","session_id":"s1","future_field":true}"#;
    let frame: ServerFrame = serde_json::from_str(json).unwrap();
    assert_eq!(
        frame.event,
        ApiEvent::TurnDone {
            session_id: "s1".into(),
            success: None,
            stop_reason: None,
            pending_soft_interrupts: None,
        }
    );
}

#[test]
fn request_roundtrip() {
    let reqs = [
        ApiRequest::Hello {
            min_version: 1,
            max_version: 1,
            client: "test/0".into(),
            supports_inline_html: false,
            supports_tool_output_delta: false,
            supports_user_response: false,
        },
        ApiRequest::ListSessions {
            include_archived: false,
            limit: None,
        },
        ApiRequest::ArchiveSession {
            session_id: "s1".into(),
        },
        ApiRequest::RestoreSession {
            session_id: "s1".into(),
        },
        ApiRequest::SetRetentionPolicy {
            archive_after_days: Some(30),
        },
        ApiRequest::CreateSession {
            working_dir: None,
            system_prompt: None,
            tool_allowlist: None,
            read_only: false,
        },
        ApiRequest::AttachSession {
            session_id: "s1".into(),
        },
        ApiRequest::Cancel {
            session_id: "s1".into(),
        },
        ApiRequest::PermissionResponse {
            session_id: "s1".into(),
            request_id: "p1".into(),
            decision: PermissionDecision::Allow,
        },
        ApiRequest::GetRuntimeInfo {
            session_id: "s1".into(),
        },
        ApiRequest::SetApiKey {
            provider: "gemini".into(),
            api_key: "secret".into(),
        },
        ApiRequest::ClearApiKey {
            provider: "gemini".into(),
        },
        ApiRequest::ReadFile {
            session_id: "s1".into(),
            path: "src/lib.rs".into(),
            max_bytes: Some(1024),
        },
        ApiRequest::FindFiles {
            session_id: "s1".into(),
            query: "lib".into(),
            limit: Some(10),
        },
        ApiRequest::SearchText {
            session_id: "s1".into(),
            query: "needle".into(),
            path: Some("src".into()),
            limit: Some(10),
        },
        ApiRequest::FileStatus {
            session_id: "s1".into(),
            path: "src/lib.rs".into(),
        },
        ApiRequest::GetTodoState {
            session_id: "s1".into(),
        },
        ApiRequest::AckTodoFollowUp {
            session_id: "s1".into(),
            effects: jcode_todo_policy::TodoEffects {
                clear_gate_observations: true,
                mark_long_session_review_delivered: false,
            },
        },
        ApiRequest::Ping,
    ];
    for req in reqs {
        let frame = ClientFrame::new(1, req);
        let json = serde_json::to_string(&frame).unwrap();
        let back: ClientFrame = serde_json::from_str(&json).unwrap();
        assert_eq!(frame, back);
    }
}

#[test]
fn client_handshake_over_in_memory_pipe() {
    // Server side scripted: one hello_ok line.
    let reply = serde_json::to_string(&ServerFrame::reply(
        1,
        ApiEvent::HelloOk {
            version: 1,
            server: "jcode/test".into(),
            capabilities: vec!["sessions".into()],
        },
    ))
    .unwrap()
        + "\n";
    let mut out: Vec<u8> = Vec::new();
    let mut client = HarnessClient::new(std::io::BufReader::new(reply.as_bytes()), &mut out);
    let frame = client.hello("test-client/0.1").unwrap();
    match frame.event {
        ApiEvent::HelloOk { version, .. } => assert_eq!(version, 1),
        other => panic!("unexpected event: {other:?}"),
    }
    let sent = String::from_utf8(out).unwrap();
    assert!(sent.contains(r#""req":"hello""#), "sent: {sent}");
}

#[path = "sdk_parity.rs"]
mod sdk_parity;
#[path = "session_frames.rs"]
mod session_frames;

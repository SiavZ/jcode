// Purpose: Check reconnect notices, hidden reminders, side panels, text framing, tool configuration and stop reasons.
// Invariants: Read old unframed deltas and omitted controls while retaining unknown future stop reasons.
// Outbound module/file tree:
// crates/jcode-harness-api/src/harness_api_tests/session_frames.rs
// ├── crates/jcode-harness-api/src/events.rs
// ├── crates/jcode-harness-api/src/lib.rs
// ├── crates/jcode-harness-api/src/requests.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-side-panel-types/src/lib.rs
// └── external: serde_json [test]
use crate::*;

#[test]
fn session_recovery_wire_shape_roundtrips_optional_notice() {
    for reconnect_notice in [None, Some("reconnected".into())] {
        let frame = ServerFrame::event(ApiEvent::SessionRecovery {
            session_id: "s1".into(),
            continuation_message: "continue task".into(),
            reconnect_notice: reconnect_notice.clone(),
        });
        let wire = serde_json::to_value(&frame).unwrap();
        assert_eq!(wire["ev"], "session_recovery");
        assert_eq!(wire["session_id"], "s1");
        assert_eq!(wire["continuation_message"], "continue task");
        assert_eq!(
            wire.get("reconnect_notice").is_some(),
            reconnect_notice.is_some()
        );
        assert!(wire.get("reply_to").is_none());
        assert_eq!(serde_json::from_value::<ServerFrame>(wire).unwrap(), frame);
    }
}

#[test]
fn hidden_system_reminder_wire_shape_and_legacy_default() {
    let frame = ClientFrame::new(
        12,
        ApiRequest::SendMessage {
            session_id: "s1".into(),
            content: String::new(),
            system_reminder: Some("continue task".into()),
            images: vec![],
            no_reply: false,
        },
    );
    let wire = serde_json::to_value(&frame).unwrap();
    assert_eq!(wire["content"], "");
    assert_eq!(wire["system_reminder"], "continue task");
    assert!(wire.get("no_reply").is_none());
    assert_eq!(serde_json::from_value::<ClientFrame>(wire).unwrap(), frame);
    let legacy: ClientFrame = serde_json::from_str(
        r#"{"v":1,"id":13,"req":"send_message","session_id":"s1","content":"hello"}"#,
    )
    .unwrap();
    assert!(matches!(
        legacy.request,
        ApiRequest::SendMessage {
            system_reminder: None,
            ..
        }
    ));
}

#[test]
fn side_panel_state_shared_types_roundtrip() {
    let snapshot = SidePanelSnapshot {
        focus_revision: 0,
        focused_page_id: Some("notes".into()),
        pages: vec![SidePanelPage {
            id: "notes".into(),
            title: "Notes".into(),
            file_path: "/notes.md".into(),
            content: "# Hello\n```mermaid\ngraph LR; A-->B\n```".into(),
            source: SidePanelPageSource::LinkedFile,
            updated_at_ms: 42,
            ..Default::default()
        }],
    };
    let mut pdf_snapshot = snapshot.clone();
    pdf_snapshot.focus_revision = 123;
    pdf_snapshot.pages[0].format = jcode_side_panel_types::SidePanelPageFormat::Pdf;
    pdf_snapshot.pages[0].pdf_data = Some("JVBERi0xLjQKJSVFT0Y=".into());
    pdf_snapshot.pages[0].content = "PDF document fallback".into();
    for snapshot in [snapshot, pdf_snapshot, SidePanelSnapshot::default()] {
        let frame = ServerFrame::event(ApiEvent::SidePanelState {
            session_id: "s1".into(),
            snapshot,
        });
        let wire = serde_json::to_value(&frame).unwrap();
        assert_eq!(wire["ev"], "side_panel_state");
        assert_eq!(wire["session_id"], "s1");
        assert_eq!(serde_json::from_value::<ServerFrame>(wire).unwrap(), frame);
    }
}

#[test]
fn text_framing_is_additive_and_accepts_unframed_legacy_deltas() {
    let old = r#"{"v":1,"ev":"text_delta","session_id":"s1","text":"hello"}"#;
    let frame: ServerFrame = serde_json::from_str(old).unwrap();
    assert!(matches!(
        frame.event,
        ApiEvent::TextDelta {
            message_id: None,
            ..
        }
    ));
    assert_eq!(serde_json::to_string(&frame).unwrap(), old);
    for event in [
        ApiEvent::TextDelta {
            session_id: "s1".into(),
            text: "hi".into(),
            message_id: Some("m1".into()),
        },
        ApiEvent::TextDone {
            session_id: "s1".into(),
            message_id: Some("m1".into()),
        },
        ApiEvent::TextReplace {
            session_id: "s1".into(),
            text: "".into(),
            message_id: Some("m1".into()),
        },
    ] {
        let frame = ServerFrame::event(event);
        let wire = serde_json::to_value(&frame).unwrap();
        assert_eq!(wire["message_id"], "m1");
        assert_eq!(
            serde_json::from_value::<ServerFrame>(wire).unwrap().event,
            frame.event
        );
    }
}

#[test]
fn session_tool_control_wire_shapes_and_defaults() {
    use serde_json::json;
    for tools in [
        json!({}),
        json!({"enabled":null}),
        json!({"enabled":[]}),
        json!({"enabled":["read"],"disabled":["bash"],"custom":[{"name":"lookup","description":"Look up","parameters":{"type":"object"}}]}),
    ] {
        let wire = json!({"v":1,"id":1,"req":"configure_tools","session_id":"s1","tools":tools});
        let frame: ClientFrame = serde_json::from_value(wire).unwrap();
        let ApiRequest::ConfigureTools { tools: config, .. } = &frame.request else {
            panic!()
        };
        assert_eq!(
            config.enabled,
            tools
                .get("enabled")
                .filter(|v| !v.is_null())
                .map(|v| serde_json::from_value(v.clone()).unwrap())
        );
        assert_eq!(
            serde_json::from_value::<ClientFrame>(serde_json::to_value(&frame).unwrap()).unwrap(),
            frame
        );
    }
    for wire in [
        json!({"v":1,"id":2,"req":"list_tools","session_id":"s1"}),
        json!({"v":1,"id":3,"req":"tool_result","session_id":"s1","call_id":"c1","output":"ok"}),
        json!({"v":1,"id":4,"req":"tool_result","session_id":"s1","call_id":"c1","output":"","error":"failed"}),
    ] {
        let frame: ClientFrame = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(serde_json::to_value(frame).unwrap(), wire);
    }
    for wire in [
        json!({"v":1,"reply_to":2,"ev":"tools","session_id":"s1","tools":[{"name":"read","description":"Read file","parameters":{"type":"object"}}]}),
        json!({"v":1,"ev":"tool_call","session_id":"s1","call_id":"c1","name":"lookup","input":{"key":1}}),
    ] {
        let frame: ServerFrame = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(serde_json::to_value(frame).unwrap(), wire);
    }
    for parameters in [json!(null), json!([]), json!("object"), json!(42)] {
        assert!(
            serde_json::from_value::<SessionToolDefinition>(
                json!({"name":"bad","description":"bad","parameters":parameters})
            )
            .is_err()
        );
    }
    assert_eq!(
        serde_json::to_value(ToolConfiguration::default()).unwrap(),
        json!({})
    );
}

#[test]
fn turn_stopped_schema_and_future_reason_compatibility() {
    for reason in [
        "interrupted",
        "failure",
        "crash",
        "provider_guardrail",
        "limit_reached",
    ] {
        let wire = serde_json::json!({"v":1,"ev":"turn_stopped","session_id":"s1","reason":reason,"message":"Explanation"});
        let frame: ServerFrame = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(serde_json::to_value(frame).unwrap(), wire);
    }
    let wire = serde_json::json!({"v":1,"ev":"turn_stopped","session_id":"s1","reason":"future_reason","message":"Explanation","provider_stop_reason":"refusal"});
    let frame: ServerFrame = serde_json::from_value(wire).unwrap();
    assert!(
        matches!(frame.event, ApiEvent::TurnStopped { reason: TurnStopReason::Unknown, provider_stop_reason: Some(reason), .. } if reason == "refusal")
    );
    let done: ServerFrame =
        serde_json::from_value(serde_json::json!({"v":1,"ev":"turn_done","session_id":"s1"}))
            .unwrap();
    assert!(matches!(done.event, ApiEvent::TurnDone { .. }));
}

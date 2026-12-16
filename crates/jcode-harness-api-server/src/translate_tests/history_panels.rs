// Purpose: Check history statistics, image boundaries and side panel and applet hydration.
// Invariants: Active turns hide incomplete response statistics and panel state follows correlated attachments.
// Outbound module/file tree:
// crates/jcode-harness-api-server/src/translate_tests/history_panels.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-harness-api-server/src/translate/events.rs
// ├── crates/jcode-harness-api-server/src/translate/requests.rs
// ├── crates/jcode-harness-api-server/src/translate_attachment_recovery_tests.rs
// ├── crates/jcode-harness-api-server/src/translate_tests.rs
// ├── crates/jcode-harness-api/src/lib.rs
// └── external: serde_json [test]

use super::*;

#[test]
fn history_image_boundaries_survive_loss_of_tool_data() {
    let mut state = state_with_session();
    let out = state.api_request_to_legacy(&json!({"req": "get_history", "id": 4}));
    let Outbound::Legacy(get) = &out[0] else {
        panic!("expected legacy request")
    };
    let frames = state.legacy_event_to_api(&json!({
        "type": "history", "id": get["id"], "session_id": "s1",
        "messages": [
            {"role": "assistant", "content": "before"},
            {"role": "tool", "content": "read image", "tool_data": {"id": "read-1", "name": "read"}},
            {"role": "assistant", "content": "after"}
        ],
        "images": [{"media_type": "image/png", "data": "bytes", "label": null,
            "source": {"kind": "tool_result", "tool_name": "read"},
            "anchor": {"kind": "tool_call", "id": "read-1"}, "history_message_index": 2}]
    }));
    let ApiEvent::History {
        messages, images, ..
    } = &frames[0].event
    else {
        panic!("expected history")
    };
    assert_eq!(messages.len(), 3);
    assert_eq!(messages[1].role, "tool");
    let tool = messages[1]
        .tool
        .as_ref()
        .expect("tool rows carry their call");
    assert_eq!((tool.id.as_str(), tool.name.as_str()), ("read-1", "read"));
    assert!(messages[0].tool.is_none());
    assert_eq!(images.len(), 1);
    assert_eq!(images[0].history_message_index, Some(2));
    assert_eq!(
        messages[images[0].history_message_index.unwrap()].content,
        "after"
    );
}

#[test]
fn history_response_stats_roundtrip_and_active_turn_suppression() {
    for active in [false, true] {
        let mut state = state_with_session();
        let out = state.api_request_to_legacy(&json!({"req":"get_history", "id":44}));
        let Outbound::Legacy(request) = &out[0] else {
            panic!("expected history request")
        };
        let stats = json!({"input_tokens":30,"output_tokens":4,"cache_read_tokens":6,"cache_creation_tokens":8});
        let frames = state.legacy_event_to_api(&json!({
            "type":"history", "id":request["id"], "session_id":"s1",
            "messages":[
                {"role":"user","content":"earlier"},
                {"role":"assistant","content":"earlier answer","response_stats":stats},
                {"role":"user","content":"current"},
                {"role":"assistant","content":"current answer","response_stats":stats}
            ], "activity":{"is_processing":active}
        }));
        let ApiEvent::History { messages, .. } = &frames[0].event else {
            panic!("expected history")
        };
        assert!(messages[0].response_stats.is_none());
        let previous = messages[1].response_stats.as_ref().unwrap();
        assert_eq!(previous.input_tokens, Some(30));
        assert_eq!(previous.output_tokens, Some(4));
        assert_eq!(previous.cache_read_tokens, Some(6));
        assert_eq!(previous.cache_creation_tokens, Some(8));
        assert_eq!(previous.duration_secs, None);
        assert_eq!(messages[3].response_stats.is_some(), !active);
    }
}

#[test]
fn history_response_stats_old_and_malformed_fields_are_optional() {
    let mut state = state_with_session();
    let out = state.api_request_to_legacy(&json!({"req":"get_history", "id":45}));
    let Outbound::Legacy(request) = &out[0] else {
        panic!("expected history request")
    };
    let frames =
        state.legacy_event_to_api(&json!({"type":"history", "id":request["id"], "messages":[
            {"role":"assistant","content":"old"},
            {"role":"assistant","content":"bad","response_stats":{"input_tokens":"oops"}}
        ]}));
    let ApiEvent::History { messages, .. } = &frames[0].event else {
        panic!("expected history")
    };
    assert!(
        messages
            .iter()
            .all(|message| message.response_stats.is_none())
    );
}

#[test]
fn history_response_stats_cross_real_render_protocol_and_sdk_boundary() {
    let mut session = jcode_base::session::Session::create(None, None);
    session.messages = serde_json::from_value(json!([
        {"id":"u","role":"user","content":[{"type":"text","text":"question"}]},
        {"id":"a","role":"assistant","content":[{"type":"text","text":"answer"}],
            "token_usage":{"input_tokens":123,"output_tokens":45,"cache_read_input_tokens":7,"cache_creation_input_tokens":8}}
    ])).unwrap();
    let legacy: Vec<_> = jcode_base::session::render_messages(&session)
        .into_iter()
        .map(|row| jcode_base::protocol::HistoryMessage {
            role: row.role,
            content: row.content,
            tool_calls: None,
            tool_data: row.tool_data,
            response_stats: row.response_stats,
        })
        .collect();
    let mut state = state_with_session();
    let out = state.api_request_to_legacy(&json!({"req":"get_history", "id":46}));
    let Outbound::Legacy(request) = &out[0] else {
        panic!("expected history request")
    };
    let frames = state.legacy_event_to_api(&json!({"type":"history", "id":request["id"],
        "messages":legacy,"activity":{"is_processing":false}}));
    let ApiEvent::History { messages, .. } = &frames[0].event else {
        panic!("expected history")
    };
    let stats = messages[1].response_stats.as_ref().unwrap();
    assert_eq!(stats.input_tokens, Some(123));
    assert_eq!(stats.output_tokens, Some(45));
    assert_eq!(stats.cache_read_tokens, Some(7));
    assert_eq!(stats.cache_creation_tokens, Some(8));
    assert_eq!(stats.duration_secs, None);
}

fn markdown_panel() -> Value {
    json!({"focused_page_id":"notes","pages":[{"id":"notes","title":"Notes",
        "file_path":"/notes.md","format":"markdown","source":"managed",
        "content":"# Notes\n```mermaid\ngraph LR; A-->B\n```","updated_at_ms":42}]})
}

#[test]
fn pdf_panels_opt_in_and_survive_native_api_attach_reconnect_and_live_updates() {
    let snapshot = json!({"focus_revision":123,"focused_page_id":"report","pages":[{
        "id":"report","title":"Report","file_path":"/report.pdf","format":"pdf",
        "source":"linked_file","content":"PDF document fallback","updated_at_ms":42,
        "pdf_data":"JVBERi0xLjQKJSVFT0Y="
    }]});
    for action in ["create_session", "attach_session"] {
        let mut state = BridgeState::default();
        let actions = state.api_request_to_legacy(&json!({
            "req":action,"id":71,"session_id":"recover","working_dir":"/workspace"
        }));
        assert!(actions.iter().any(|action| matches!(action,
            Outbound::Legacy(request) if request["type"] == "subscribe"
                && request["supports_pdf_panels"] == true
        )));
    }
    let mut state = BridgeState::default();
    for _ in 0..2 {
        let (mut history, reply) =
            attachment_recovery_tests::recovery_attach(&mut state, Some("recover"));
        history["side_panel"] = snapshot.clone();
        state.legacy_event_to_api(&reply);
        assert_panel(
            &state.legacy_event_to_api(&history),
            "recover",
            snapshot.clone(),
        );
        assert_panel(
            &state.legacy_event_to_api(&json!({
                "type":"side_panel_state","snapshot":snapshot
            })),
            "recover",
            snapshot.clone(),
        );
    }
}

fn assert_panel(frames: &[ServerFrame], session: &str, snapshot: Value) {
    let panels: Vec<_> = frames
        .iter()
        .filter(|f| matches!(f.event, ApiEvent::SidePanelState { .. }))
        .collect();
    assert_eq!(panels.len(), 1);
    assert_eq!(
        panels[0],
        &ServerFrame::event(ApiEvent::SidePanelState {
            session_id: session.into(),
            snapshot: serde_json::from_value(snapshot).unwrap(),
        })
    );
}

#[test]
fn side_panel_live_updates_preserve_content_focus_and_session_routing() {
    let mut state = state_with_session();
    for snapshot in [markdown_panel(), json!({})] {
        assert_panel(
            &state.legacy_event_to_api(&json!({"type":"side_panel_state", "snapshot":snapshot})),
            "s1",
            snapshot,
        );
    }
    assert_panel(
        &state.legacy_event_to_api(
            &json!({"type":"side_panel_state", "session_id":"other", "snapshot":markdown_panel()}),
        ),
        "other",
        markdown_panel(),
    );
    assert_eq!(state.session_id.as_deref(), Some("s1"));
    for snapshot in [Value::Null, json!({"pages":"broken"})] {
        assert!(
            state
                .legacy_event_to_api(&json!({"type":"side_panel_state","snapshot":snapshot}))
                .is_empty()
        );
    }
    assert!(
        BridgeState::default()
            .legacy_event_to_api(&json!({"type":"side_panel_state", "snapshot":markdown_panel()}))
            .is_empty()
    );
}

#[test]
fn side_panel_attach_and_reconnect_hydrate_in_either_order_and_clear_empty() {
    for history_first in [false, true] {
        for target in [None, Some("recover")] {
            let mut state = BridgeState::default();
            for snapshot in [Some(markdown_panel()), None] {
                let (mut history, state_reply) =
                    attachment_recovery_tests::recovery_attach(&mut state, target);
                if let Some(snapshot) = &snapshot {
                    history["side_panel"] = snapshot.clone();
                }
                if !history_first {
                    state.legacy_event_to_api(&state_reply);
                }
                assert_panel(
                    &state.legacy_event_to_api(&history),
                    "recover",
                    snapshot.unwrap_or(json!({})),
                );
                if history_first {
                    state.legacy_event_to_api(&state_reply);
                }
                assert!(state.legacy_event_to_api(&history).is_empty());
            }
        }
    }
}

#[test]
fn side_panel_state_hydration_requires_correlated_attachment() {
    let mut state = BridgeState::default();
    let (_, mut reply) = attachment_recovery_tests::recovery_attach(&mut state, Some("recover"));
    reply["side_panel"] = markdown_panel();
    let mut wrong = reply.clone();
    wrong["session_id"] = json!("other");
    assert!(state.legacy_event_to_api(&wrong).is_empty());
    wrong = reply.clone();
    wrong["id"] = json!(u64::MAX);
    assert!(state.legacy_event_to_api(&wrong).is_empty());
    assert_panel(
        &state.legacy_event_to_api(&reply),
        "recover",
        markdown_panel(),
    );
}

#[test]
fn side_panel_history_refresh_hydrates_but_catalog_does_not_clear_panel() {
    let mut state = state_with_session();
    let actions =
        state.api_request_to_legacy(&json!({"req":"get_history", "id":12, "session_id":"s1"}));
    let Outbound::Legacy(request) = &actions[0] else {
        panic!("history request")
    };
    assert_panel(&state.legacy_event_to_api(&json!({"type":"history", "id":request["id"], "session_id":"s1", "messages":[], "side_panel":markdown_panel()})), "s1", markdown_panel());
    let (_, _) = attachment_recovery_tests::recovery_attach(&mut state, Some("recover"));
    let id = state.pending_model_probe.unwrap();
    let frames =
        state.legacy_event_to_api(&json!({"type":"history", "id":id, "session_id":"recover"}));
    assert!(
        !frames
            .iter()
            .any(|f| matches!(f.event, ApiEvent::SidePanelState { .. }))
    );
}

/// Applet actions and closes forward to the daemon with their payload, and
/// live applet state reaches clients as a full snapshot.
#[test]
fn applet_requests_and_state_translate() {
    let mut state = state_with_session();
    let out = state.api_request_to_legacy(&json!({
        "id": 3, "req": "applet_action", "session_id": "s", "instance": "chart-1",
        "action": {"action": "select", "args": {"i": 2}}, "state": {"q": "x"}, "source_key": "row",
    }));
    match &out[0] {
        Outbound::Legacy(v) => {
            assert_eq!(v["type"], "applet_action");
            assert_eq!(v["instance"], "chart-1");
            assert_eq!(v["action"]["action"], "select");
            assert_eq!(v["state"]["q"], "x");
            assert_eq!(v["source_key"], "row");
        }
        other => panic!("unexpected: {other:?}"),
    }
    let out = state.api_request_to_legacy(&json!({
        "id": 4, "req": "close_applet", "session_id": "s", "instance": "chart-1",
    }));
    assert!(matches!(&out[0], Outbound::Legacy(v) if v["type"] == "close_applet"));
    let frames = state.legacy_event_to_api(&json!({
        "type": "applet_state", "session_id": "s", "snapshot": {"instances": []},
    }));
    assert!(matches!(
        &frames[..],
        [ServerFrame { event: ApiEvent::AppletState { snapshot, .. }, .. }] if snapshot.instances.is_empty()
    ));
}

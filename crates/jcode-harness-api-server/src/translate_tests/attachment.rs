// Purpose: Exercise creation options, attachment correlation, MCP readiness and disconnect policies.
// Invariants: Explicit attachment defers directory selection to the daemon and failed subscription clears pending state.
// Outbound module/file tree:
// crates/jcode-harness-api-server/src/translate_tests/attachment.rs
// ├── crates/jcode-harness-api-server/src/translate/events.rs
// ├── crates/jcode-harness-api-server/src/translate/requests.rs
// ├── crates/jcode-harness-api-server/src/translate_tests.rs
// ├── crates/jcode-harness-api/src/lib.rs
// ├── external: serde_json [test]
// └── external: std [test]

use super::*;

#[test]
fn mcp_ready_from_empty_config_follows_correlated_attach() {
    let mut state = BridgeState {
        pending_attach_id: Some((101, 7, None)),
        ..Default::default()
    };
    let sid = "mcp-attach-fixture";
    let ready = json!({"type":"mcp_ready","session_id":sid,"tool_count":0,"failed_servers":[]});
    assert!(state.legacy_event_to_api(&ready).is_empty());
    let frames = state.legacy_event_to_api(
        &json!({"type":"state","id":101,"session_id":sid,"is_processing":false}),
    );
    assert!(matches!(&frames[0].event, ApiEvent::Attached { .. }));
    assert!(
        matches!(&frames[1].event, ApiEvent::McpReady { session_id, tool_count: 0, failed_servers } if session_id == sid && failed_servers.is_empty())
    );
}

#[test]
fn mcp_ready_preserves_source_session_and_reports_partial_failure() {
    let mut state = BridgeState {
        session_id: Some("current".into()),
        ..Default::default()
    };
    assert!(
        state
            .legacy_event_to_api(&json!({"type":"mcp_status","servers":["fast:1"]}))
            .is_empty()
    );
    let frames = state.legacy_event_to_api(&json!({"type":"mcp_ready","session_id":"original","tool_count":1,"failed_servers":["slow"]}));
    assert!(
        matches!(frames.as_slice(), [ServerFrame {event: ApiEvent::McpReady {session_id, tool_count: 1, failed_servers}, ..}] if session_id == "original" && failed_servers == &["slow"])
    );
}

#[test]
fn create_session_forwards_full_system_prompt_including_empty() {
    for prompt in ["You are a helpful tutor.\nAnswer briefly.", ""] {
        let mut state = BridgeState::default();
        let out = state.api_request_to_legacy(&json!({
            "req": "create_session", "id": 1, "system_prompt": prompt,
        }));
        let Outbound::Legacy(value) = &out[0] else {
            panic!("expected legacy outbound");
        };
        assert_eq!(value["system_prompt"], prompt);
    }
}

#[test]
fn attach_session_does_not_forward_system_prompt_override() {
    let mut state = BridgeState::default();
    let out = state.api_request_to_legacy(&json!({
        "req": "attach_session", "id": 1, "session_id": "existing",
        "system_prompt": "must not replace the existing prompt",
    }));
    let Outbound::Legacy(value) = &out[0] else {
        panic!("expected legacy outbound");
    };
    assert!(value.get("system_prompt").is_none());
}

#[test]
fn create_session_preserves_explicit_working_dir() {
    let mut state = BridgeState::default();
    let out = state.api_request_to_legacy(&json!({
        "req": "create_session",
        "id": 1,
        "working_dir": "/workspace/explicit",
    }));
    let Outbound::Legacy(value) = &out[0] else {
        panic!("expected legacy outbound");
    };
    assert_eq!(value["working_dir"], "/workspace/explicit");
}

#[test]
fn created_session_reports_requested_working_dir_before_first_prompt() {
    let _home = ScopedJcodeHome::new("create-unpersisted-working-dir");
    let mut state = BridgeState::default();
    let out = state.api_request_to_legacy(&json!({
        "req": "create_session", "id": 7, "working_dir": "/workspace/fresh",
    }));
    let Outbound::Legacy(probe) = &out[1] else {
        panic!("expected state")
    };
    let reply = state.legacy_event_to_api(&json!({
        "type": "state", "id": probe["id"], "session_id": "fresh",
        "message_count": 0, "is_processing": false,
    }));
    let ApiEvent::Attached { session } = &reply[0].event else {
        panic!("expected attached")
    };
    assert_eq!(session.working_dir.as_deref(), Some("/workspace/fresh"));
    assert!(state.pending_create_dir.is_none());
}

#[test]
fn attach_session_defers_to_daemon_even_with_persisted_working_dir() {
    let home = ScopedJcodeHome::new("attach-working-dir");
    let original = home.path.join("original");
    std::fs::create_dir_all(&original).unwrap();
    write_session_record(&home.path, "existing", &original);
    let mut state = BridgeState::default();
    let out = state.api_request_to_legacy(&json!({
        "req": "attach_session",
        "id": 1,
        "session_id": "existing",
    }));
    let Outbound::Legacy(value) = &out[0] else {
        panic!("expected legacy outbound");
    };
    assert_eq!(value["target_session_id"], "existing");
    assert!(
        value.get("working_dir").is_none(),
        "disk cwd must not override a newer live root"
    );
}

#[test]
fn attach_session_without_persisted_working_dir_reclaims_live_target() {
    let _home = ScopedJcodeHome::new("attach-missing-working-dir");
    let mut state = BridgeState::default();
    let out = state.api_request_to_legacy(&json!({
        "req": "attach_session", "id": 41, "session_id": "live-empty",
    }));
    assert_eq!(out.len(), 3);
    let Outbound::Legacy(subscribe) = &out[0] else {
        panic!("expected subscribe")
    };
    assert_eq!(subscribe["type"], "subscribe");
    assert_eq!(subscribe["target_session_id"], "live-empty");
    assert!(subscribe.get("working_dir").is_none());
    let Outbound::Legacy(probe) = &out[1] else {
        panic!("expected state")
    };
    let reply = state.legacy_event_to_api(&json!({
        "type": "state", "id": probe["id"], "session_id": "live-empty",
        "message_count": 0, "is_processing": false,
    }));
    assert_eq!(reply.len(), 2);
    assert_eq!(reply[0].reply_to, Some(41));
    assert!(
        matches!(&reply[0].event, ApiEvent::Attached { session } if session.session_id == "live-empty")
    );
    assert_eq!(state.session_id.as_deref(), Some("live-empty"));
    assert!(state.pending_attach_id.is_none());
    assert!(state.pending_attach_subscribe_id.is_none());
}

#[test]
fn attach_session_unknown_target_error_is_correlated_and_clears_pending_attach() {
    let _home = ScopedJcodeHome::new("attach-unknown-target");
    let mut state = BridgeState::default();
    let out = state.api_request_to_legacy(&json!({
        "req": "attach_session", "id": 43, "session_id": "missing",
    }));
    let Outbound::Legacy(subscribe) = &out[0] else {
        panic!("expected subscribe")
    };
    let frames = state.legacy_event_to_api(&json!({
        "type": "error", "id": subscribe["id"],
        "message": "Unknown session 'missing' or session has no working directory",
    }));
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0].reply_to, Some(43));
    assert!(matches!(
        frames[0].event,
        ApiEvent::Error {
            code: ErrorCode::UnknownSession,
            ..
        }
    ));
    assert!(state.pending_attach_id.is_none());
    assert!(state.pending_model_probe.is_none());
    assert!(state.session_id.is_none());
    let event = only_reply_event(state.api_request_to_legacy(&json!({
        "req": "clear_session", "id": 44, "session_id": "missing",
    })));
    assert!(matches!(event, ApiEvent::Error { .. }));
}

#[test]
fn subscribe_forwards_hello_client_name() {
    let mut state = BridgeState {
        client_name: Some("jcode-ios/0.3.0".into()),
        ..Default::default()
    };
    let out =
        state.api_request_to_legacy(&json!({"req": "attach_session", "id": 1, "session_id": "s1"}));
    let Outbound::Legacy(value) = &out[0] else {
        panic!("expected legacy outbound");
    };
    assert_eq!(value["client_name"], "jcode-ios/0.3.0");

    let mut state = BridgeState::default();
    let out = state.api_request_to_legacy(&json!({"req": "create_session", "id": 1}));
    let Outbound::Legacy(value) = &out[0] else {
        panic!("expected legacy outbound");
    };
    assert!(value.get("client_name").is_none());
}

#[test]
fn mobile_sessions_continue_after_transport_disconnect() {
    for client in [
        "jcode-ios",
        "jcode-android",
        "jcode-ios/0.3.0",
        "jcode-android/1.0",
    ] {
        for req in ["create_session", "attach_session"] {
            let mut state = BridgeState {
                client_name: Some(client.into()),
                ..Default::default()
            };
            let out = state.api_request_to_legacy(&json!({
                "req": req, "id": 1, "session_id": "mobile-session",
            }));
            let Outbound::Legacy(subscribe) = &out[0] else {
                panic!("expected subscribe for {client} {req}");
            };
            assert_eq!(subscribe["continue_on_disconnect"], true, "{client} {req}");
            assert!(subscribe.get("crash_on_disconnect").is_none());
        }
    }
}

#[test]
fn non_mobile_sessions_keep_existing_disconnect_policy() {
    for client in [
        None,
        Some("jcode-desktop-linux"),
        Some("custom-sdk"),
        Some("jcode-ios-other"),
    ] {
        for req in ["create_session", "attach_session"] {
            let desktop = client == Some("jcode-desktop-linux");
            let mut state = BridgeState::with_crash_on_disconnect(desktop);
            state.client_name = client.map(str::to_owned);
            let out = state.api_request_to_legacy(&json!({
                "req": req, "id": 1, "session_id": "session",
            }));
            let Outbound::Legacy(subscribe) = &out[0] else {
                panic!("expected subscribe");
            };
            assert!(subscribe.get("continue_on_disconnect").is_none());
            assert_eq!(
                subscribe["crash_on_disconnect"].as_bool().unwrap_or(false),
                desktop
            );
        }
    }
}

#[test]
fn desktop_owned_session_requests_crash_on_disconnect() {
    let mut state = BridgeState::with_crash_on_disconnect(true);
    let out = state.api_request_to_legacy(&json!({"req": "create_session", "id": 1}));
    let Outbound::Legacy(value) = &out[0] else {
        panic!("expected legacy outbound");
    };
    assert_eq!(value["crash_on_disconnect"], true);
}

#[test]
fn detach_disarms_crash_on_disconnect() {
    let mut state = BridgeState::with_crash_on_disconnect(true);
    state.session_id = Some("abc".into());
    let out = state.api_request_to_legacy(&json!({
        "req": "detach_session",
        "id": 2,
        "session_id": "abc",
    }));
    let Outbound::Legacy(value) = &out[0] else {
        panic!("expected legacy outbound");
    };
    assert_eq!(value["type"], "prepare_disconnect");
}

#[test]
fn state_event_answers_pending_attach() {
    let home = ScopedJcodeHome::new("attach-title");
    let project = home.path.join("project");
    std::fs::create_dir_all(&project).unwrap();
    write_session_record_with_titles(
        &home.path,
        "abc",
        &project,
        Some("Generated attach title"),
        Some("Persisted attach rename"),
    );
    let mut state = BridgeState::default();
    let out = state.api_request_to_legacy(&json!({"req": "create_session", "id": 5}));
    assert_eq!(
        out.len(),
        3,
        "subscribe + state chase + model catalog probe"
    );
    let Outbound::Legacy(state_req) = &out[1] else {
        panic!("expected legacy state request");
    };
    assert_eq!(state_req["type"], "state");
    let state_id = state_req["id"].as_u64().unwrap();

    // A subscribe `done` must not leak a turn_done.
    let done = state.legacy_event_to_api(&json!({"type": "done", "id": 1}));
    assert!(done.is_empty());

    let frames = state.legacy_event_to_api(&json!({
        "type": "state", "id": state_id, "session_id": "abc",
        "message_count": 0, "is_processing": false,
    }));
    assert_eq!(frames.len(), 2);
    assert_eq!(frames[0].reply_to, Some(5));
    match &frames[0].event {
        ApiEvent::Attached { session } => {
            assert_eq!(session.session_id, "abc");
            assert_eq!(session.title.as_deref(), Some("Persisted attach rename"));
            assert_eq!(session.working_dir.as_deref(), project.to_str());
        }
        other => panic!("unexpected: {other:?}"),
    }
    assert_eq!(state.session_id.as_deref(), Some("abc"));
}

#[test]
fn create_session_in_a_jcode_checkout_requests_selfdev() {
    // Regression: external client opens its own crate, and without the `selfdev`
    // flag the daemon hands back an agent with no self-dev tools or prompt.
    let mut state = BridgeState::default();
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(std::path::Path::parent)
        .expect("workspace root")
        .join("crates/jcode-tui");
    let out = state.api_request_to_legacy(&json!({
        "req": "create_session",
        "id": 1,
        "working_dir": repo.display().to_string(),
    }));
    let Outbound::Legacy(value) = &out[0] else {
        panic!("expected legacy outbound");
    };
    assert_eq!(value["selfdev"], json!(true));
}

#[test]
fn create_session_outside_a_checkout_leaves_selfdev_unset() {
    let mut state = BridgeState::default();
    let out = state.api_request_to_legacy(&json!({
        "req": "create_session",
        "id": 1,
        "working_dir": "/",
    }));
    let Outbound::Legacy(value) = &out[0] else {
        panic!("expected legacy outbound");
    };
    assert!(value.get("selfdev").is_none(), "got {value}");
}

// Purpose: Round-trip task assignment, stop, spawn and model listing plus notification and reload controls.
// Invariants: Keep optional model and nonce handling, legacy forced reload and account refresh defaults.
// Outbound module/file tree:
// crates/jcode-protocol/src/protocol_tests/agent_control.rs
// ├── crates/jcode-protocol/src/auth_identity.rs
// ├── crates/jcode-protocol/src/protocol_tests.rs
// ├── crates/jcode-protocol/src/transport.rs
// ├── crates/jcode-protocol/src/wire.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── external: anyhow [test]
// └── external: serde_json [test]
use super::*;

#[test]
fn test_comm_task_control_roundtrip() -> Result<()> {
    let req = Request::CommTaskControl {
        id: 58,
        session_id: "sess_coord".to_string(),
        action: "salvage".to_string(),
        task_id: "task_42".to_string(),
        target_session: Some("sess_replacement".to_string()),
        message: Some("Recover partial progress first.".to_string()),
    };
    let json = serde_json::to_string(&req)?;
    assert!(json.contains("\"type\":\"comm_task_control\""));
    let decoded = parse_request_json(&json)?;
    assert_eq!(decoded.id(), 58);
    let Request::CommTaskControl {
        session_id,
        action,
        task_id,
        target_session,
        message,
        ..
    } = decoded
    else {
        return Err(anyhow!("expected CommTaskControl"));
    };
    assert_eq!(session_id, "sess_coord");
    assert_eq!(action, "salvage");
    assert_eq!(task_id, "task_42");
    assert_eq!(target_session.as_deref(), Some("sess_replacement"));
    assert_eq!(message.as_deref(), Some("Recover partial progress first."));
    Ok(())
}

#[test]
fn test_comm_assign_task_roundtrip_without_explicit_task_id() -> Result<()> {
    let req = Request::CommAssignTask {
        id: 57,
        session_id: "sess_coord".to_string(),
        target_session: None,
        task_id: None,
        message: Some("Take the next highest-priority runnable task.".to_string()),
    };
    let json = serde_json::to_string(&req)?;
    assert!(json.contains("\"type\":\"comm_assign_task\""));
    assert!(!json.contains("\"task_id\""));
    let decoded = parse_request_json(&json)?;
    assert_eq!(decoded.id(), 57);
    let Request::CommAssignTask {
        session_id,
        target_session,
        task_id,
        message,
        ..
    } = decoded
    else {
        return Err(anyhow!("expected CommAssignTask"));
    };
    assert_eq!(session_id, "sess_coord");
    assert_eq!(target_session, None);
    assert_eq!(task_id, None);
    assert_eq!(
        message.as_deref(),
        Some("Take the next highest-priority runnable task.")
    );
    Ok(())
}

#[test]
fn test_comm_assign_task_response_roundtrip() -> Result<()> {
    let event = ServerEvent::CommAssignTaskResponse {
        id: 60,
        task_id: "task-7".to_string(),
        target_session: "sess_worker".to_string(),
    };
    let json = encode_event(&event);
    assert!(json.contains("\"type\":\"comm_assign_task_response\""));
    let decoded = parse_event_json(json.trim())?;
    let ServerEvent::CommAssignTaskResponse {
        id,
        task_id,
        target_session,
    } = decoded
    else {
        return Err(anyhow!("expected CommAssignTaskResponse"));
    };
    assert_eq!(id, 60);
    assert_eq!(task_id, "task-7");
    assert_eq!(target_session, "sess_worker");
    Ok(())
}

#[test]
fn test_comm_assign_next_roundtrip() -> Result<()> {
    let req = Request::CommAssignNext {
        id: 60,
        session_id: "sess_coord".to_string(),
        target_session: Some("sess_worker".to_string()),
        working_dir: Some("/tmp/project".to_string()),
        prefer_spawn: Some(true),
        spawn_if_needed: Some(true),
        message: Some("Take the next runnable task.".to_string()),
        model: Some("openai-api:gpt-5.5".to_string()),
        effort: Some("low".to_string()),
    };
    let json = serde_json::to_string(&req)?;
    assert!(json.contains("\"type\":\"comm_assign_next\""));
    assert!(json.contains("\"model\":\"openai-api:gpt-5.5\""));
    let decoded = parse_request_json(&json)?;
    assert_eq!(decoded.id(), 60);
    let Request::CommAssignNext {
        session_id,
        target_session,
        working_dir,
        prefer_spawn,
        spawn_if_needed,
        message,
        model,
        effort,
        ..
    } = decoded
    else {
        return Err(anyhow!("expected CommAssignNext"));
    };
    assert_eq!(session_id, "sess_coord");
    assert_eq!(target_session.as_deref(), Some("sess_worker"));
    assert_eq!(working_dir.as_deref(), Some("/tmp/project"));
    assert_eq!(prefer_spawn, Some(true));
    assert_eq!(spawn_if_needed, Some(true));
    assert_eq!(message.as_deref(), Some("Take the next runnable task."));
    assert_eq!(model.as_deref(), Some("openai-api:gpt-5.5"));
    assert_eq!(effort.as_deref(), Some("low"));
    Ok(())
}

#[test]
fn test_comm_stop_roundtrip_with_force() -> Result<()> {
    let req = Request::CommStop {
        id: 61,
        session_id: "sess_coord".to_string(),
        target_session: "sess_worker".to_string(),
        force: Some(true),
    };
    let json = serde_json::to_string(&req)?;
    assert!(json.contains("\"type\":\"comm_stop\""));
    assert!(json.contains("\"force\":true"));
    let decoded = parse_request_json(&json)?;
    assert_eq!(decoded.id(), 61);
    let Request::CommStop {
        session_id,
        target_session,
        force,
        ..
    } = decoded
    else {
        return Err(anyhow!("expected CommStop"));
    };
    assert_eq!(session_id, "sess_coord");
    assert_eq!(target_session, "sess_worker");
    assert_eq!(force, Some(true));
    Ok(())
}

#[test]
fn test_comm_spawn_roundtrip_with_optional_nonce() -> Result<()> {
    let req = Request::CommSpawn {
        id: 59,
        session_id: "sess_coord".to_string(),
        lane_id: Some("lane:1:parser".to_string()),
        working_dir: Some("/tmp/project".to_string()),
        initial_message: Some("Start here".to_string()),
        request_nonce: Some("planner-fresh-123".to_string()),
        spawn_mode: Some("headless".to_string()),
        model: Some("openai-api:gpt-5.5".to_string()),
        effort: Some("low".to_string()),
        label: Some("review auth flow".to_string()),
        agent: Some("reviewer".to_string()),
    };
    let json = serde_json::to_string(&req)?;
    assert!(json.contains("\"type\":\"comm_spawn\""));
    assert!(json.contains("\"lane_id\":\"lane:1:parser\""));
    assert!(json.contains("\"request_nonce\":\"planner-fresh-123\""));
    assert!(json.contains("\"spawn_mode\":\"headless\""));
    assert!(json.contains("\"effort\":\"low\""));
    assert!(json.contains("\"label\":\"review auth flow\""));
    assert!(json.contains("\"agent\":\"reviewer\""));
    assert!(json.contains("\"model\":\"openai-api:gpt-5.5\""));
    let decoded = parse_request_json(&json)?;
    assert_eq!(decoded.id(), 59);
    let Request::CommSpawn {
        session_id,
        lane_id,
        working_dir,
        initial_message,
        request_nonce,
        spawn_mode,
        model,
        effort,
        label,
        agent,
        ..
    } = decoded
    else {
        return Err(anyhow!("expected CommSpawn"));
    };
    assert_eq!(session_id, "sess_coord");
    assert_eq!(lane_id.as_deref(), Some("lane:1:parser"));
    assert_eq!(working_dir.as_deref(), Some("/tmp/project"));
    assert_eq!(initial_message.as_deref(), Some("Start here"));
    assert_eq!(request_nonce.as_deref(), Some("planner-fresh-123"));
    assert_eq!(spawn_mode.as_deref(), Some("headless"));
    assert_eq!(model.as_deref(), Some("openai-api:gpt-5.5"));
    assert_eq!(effort.as_deref(), Some("low"));
    assert_eq!(label.as_deref(), Some("review auth flow"));
    assert_eq!(agent.as_deref(), Some("reviewer"));
    Ok(())
}

#[test]
fn test_comm_spawn_and_assign_next_decode_model_without_effort() -> Result<()> {
    for request_type in ["comm_spawn", "comm_assign_next"] {
        let json = serde_json::json!({
            "type": request_type,
            "id": 60,
            "session_id": "sess_coord",
            "model": "gpt-5.5"
        });
        let decoded = parse_request_json(&json.to_string())?;
        match decoded {
            Request::CommSpawn {
                model,
                effort,
                label,
                ..
            } => {
                assert_eq!(model.as_deref(), Some("gpt-5.5"));
                assert_eq!(effort, None);
                assert_eq!(label, None);
            }
            Request::CommAssignNext { model, effort, .. } => {
                assert_eq!(model.as_deref(), Some("gpt-5.5"));
                assert_eq!(effort, None);
            }
            _ => return Err(anyhow!("expected spawn or assign_next")),
        }
    }
    Ok(())
}

#[test]
fn test_comm_spawn_and_assign_next_roundtrip_omitted_or_null_model() -> Result<()> {
    for request_type in ["comm_spawn", "comm_assign_next"] {
        for explicit_null in [false, true] {
            // Older clients omit the optional field. Explicit null must also work.
            let mut json = serde_json::json!({
                "type": request_type,
                "id": 60,
                "session_id": "sess_coord"
            });
            if explicit_null {
                json["model"] = serde_json::Value::Null;
            }
            let decoded = parse_request_json(&json.to_string())?;
            let encoded = serde_json::to_string(&decoded)?;
            let roundtripped = parse_request_json(&encoded)?;
            for request in [decoded, roundtripped] {
                assert_eq!(request.id(), 60);
                match request {
                    Request::CommSpawn {
                        model,
                        effort,
                        label,
                        ..
                    } => {
                        assert_eq!(model, None);
                        assert_eq!(effort, None);
                        assert_eq!(label, None);
                    }
                    Request::CommAssignNext { model, effort, .. } => {
                        assert_eq!(model, None);
                        assert_eq!(effort, None);
                    }
                    _ => return Err(anyhow!("expected spawn or assign_next")),
                }
            }
        }
    }
    Ok(())
}

#[test]
fn test_comm_list_models_roundtrip() -> Result<()> {
    let req = Request::CommListModels {
        id: 61,
        session_id: "sess_coord".to_string(),
    };
    let json = serde_json::to_string(&req)?;
    assert!(json.contains("\"type\":\"comm_list_models\""));
    let decoded = parse_request_json(&json)?;
    assert_eq!(decoded.id(), 61);
    assert!(decoded.is_lightweight_control_request());
    let Request::CommListModels { session_id, .. } = decoded else {
        return Err(anyhow!("expected CommListModels"));
    };
    assert_eq!(session_id, "sess_coord");
    Ok(())
}

#[test]
fn targeted_notification_does_not_require_subscription() -> Result<()> {
    let auth_changed = Request::NotifyAuthChanged {
        id: 93,
        provider: Some("claude".to_string()),
        auth: None,
        prefer_strongest: false,
    };
    let decoded = parse_request_json(&serde_json::to_string(&auth_changed)?)?;
    assert!(
        decoded.is_lightweight_control_request(),
        "a lone notify_auth_changed from `jcode login` must not need a Subscribe"
    );

    let request = Request::NotifySession {
        id: 92,
        session_id: "existing-session".to_string(),
        message: "scheduled reminder".to_string(),
    };
    let decoded = parse_request_json(&serde_json::to_string(&request)?)?;
    assert_eq!(decoded.id(), 92);
    assert!(decoded.is_lightweight_control_request());
    assert!(
        matches!(decoded, Request::NotifySession { session_id, message, .. }
        if session_id == "existing-session" && message == "scheduled reminder")
    );
    Ok(())
}

#[test]
fn test_reload_force_defaults_true_for_legacy_clients() -> Result<()> {
    // Old clients (and the desktop Swift enum, which has no reload case) send a
    // reload request with no `force` field. It must default to true so their
    // behavior stays unconditional, matching the pre-#291 protocol.
    let json = r#"{"type":"reload","id":7}"#;
    let decoded = parse_request_json(json)?;
    let Request::Reload { id, force } = decoded else {
        return Err(anyhow!("expected Reload"));
    };
    assert_eq!(id, 7);
    assert!(force, "missing force must default to true");
    Ok(())
}

#[test]
fn test_reload_force_roundtrip() -> Result<()> {
    for force in [false, true] {
        let req = Request::Reload { id: 9, force };
        let json = serde_json::to_string(&req)?;
        assert!(json.contains("\"type\":\"reload\""));
        let decoded = parse_request_json(&json)?;
        let Request::Reload {
            id,
            force: decoded_force,
        } = decoded
        else {
            return Err(anyhow!("expected Reload"));
        };
        assert_eq!(id, 9);
        assert_eq!(decoded_force, force);
    }
    Ok(())
}

#[test]
fn auth_refresh_preserve_model_is_optional_and_roundtrips() -> Result<()> {
    let legacy: AuthChanged = serde_json::from_str(r#"{"provider":"copilot"}"#)?;
    assert!(!legacy.preserve_model);
    assert_eq!(
        serde_json::to_value(&legacy)?,
        serde_json::json!({"provider":"copilot"})
    );
    let mut refresh = AuthChanged::new("copilot");
    refresh.preserve_model = true;
    let encoded = serde_json::to_value(&refresh)?;
    assert_eq!(encoded["preserve_model"], true);
    assert_eq!(serde_json::from_value::<AuthChanged>(encoded)?, refresh);
    Ok(())
}

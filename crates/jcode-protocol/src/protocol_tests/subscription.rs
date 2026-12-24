// Purpose: Exercise subscribe, resume, message, provider stop and context cap payloads.
// Invariants: Check omitted sync flags and optional client and tool identifiers against legacy wire shapes.
// Outbound module/file tree:
// crates/jcode-protocol/src/protocol_tests/subscription.rs
// ├── crates/jcode-protocol/src/protocol_tests.rs
// ├── crates/jcode-protocol/src/transport.rs
// ├── crates/jcode-protocol/src/wire.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── external: anyhow [test]
// └── external: serde_json [test]
use super::*;

#[test]
fn test_subscribe_request_roundtrip_preserves_session_takeover_flags() -> Result<()> {
    let req = Request::Subscribe {
        agent_profile_name: None,
        system_prompt: None,
        tool_allowlist: None,
        supports_pdf_panels: true,
        supports_user_response: true,
        supports_ask_user: false,
        supports_server_failover: false,
        supports_turn_identity: false,
        routes_tool_approvals: false,
        id: 89,
        working_dir: Some("/tmp/project".to_string()),
        selfdev: Some(true),
        target_session_id: Some("sess_target".to_string()),
        require_live: true,
        client_instance_id: Some("client-123".to_string()),
        client_has_local_history: true,
        history_base: None,
        allow_session_takeover: true,
        crash_on_disconnect: true,
        continue_on_disconnect: true,
        terminal_env: vec![("ZELLIJ_SESSION_NAME".to_string(), "sessionB".to_string())],
        account_pins: Vec::new(),
        supports_session_accounts: false,
        client_name: None,
        mcp_servers: Default::default(),
    };
    let json = serde_json::to_string(&req)?;
    assert!(json.contains("\"type\":\"subscribe\""));
    assert!(json.contains("\"require_live\":true"));
    let decoded = parse_request_json(&json)?;
    let Request::Subscribe {
        agent_profile_name: _,
        system_prompt: _,
        tool_allowlist: _,
        supports_pdf_panels,
        supports_user_response,
        supports_ask_user: _,
        supports_server_failover: _,
        supports_turn_identity: _,
        routes_tool_approvals: _,
        id,
        working_dir,
        selfdev,
        target_session_id,
        require_live,
        client_instance_id,
        client_has_local_history,
        history_base: _,
        allow_session_takeover,
        crash_on_disconnect,
        continue_on_disconnect,
        terminal_env,
        account_pins: _,
        supports_session_accounts: _,
        client_name: _,
        mcp_servers: _,
    } = decoded
    else {
        return Err(anyhow!("expected Subscribe"));
    };
    assert_eq!(id, 89);
    assert!(supports_pdf_panels);
    assert!(supports_user_response);
    assert_eq!(working_dir.as_deref(), Some("/tmp/project"));
    assert_eq!(selfdev, Some(true));
    assert_eq!(target_session_id.as_deref(), Some("sess_target"));
    assert!(require_live);
    assert_eq!(client_instance_id.as_deref(), Some("client-123"));
    assert!(client_has_local_history);
    assert!(allow_session_takeover);
    assert!(crash_on_disconnect);
    assert!(continue_on_disconnect);
    assert_eq!(
        terminal_env,
        vec![("ZELLIJ_SESSION_NAME".to_string(), "sessionB".to_string())]
    );
    Ok(())
}

#[test]
fn test_subscribe_request_defaults_optional_flags() -> Result<()> {
    let json = r#"{"type":"subscribe","id":91}"#;
    let decoded = parse_request_json(json)?;
    assert!(!serde_json::to_string(&decoded)?.contains("require_live"));
    let Request::Subscribe {
        agent_profile_name: _,
        system_prompt: _,
        tool_allowlist: _,
        supports_pdf_panels,
        supports_user_response,
        supports_ask_user: _,
        supports_server_failover: _,
        supports_turn_identity: _,
        routes_tool_approvals: _,
        id,
        working_dir,
        selfdev,
        target_session_id,
        require_live,
        client_instance_id,
        client_has_local_history,
        history_base: _,
        allow_session_takeover,
        crash_on_disconnect,
        continue_on_disconnect,
        terminal_env,
        account_pins: _,
        supports_session_accounts: _,
        client_name: _,
        mcp_servers: _,
    } = decoded
    else {
        return Err(anyhow!("expected Subscribe"));
    };
    assert_eq!(id, 91);
    assert!(!supports_pdf_panels);
    assert!(!supports_user_response);
    assert_eq!(working_dir, None);
    assert_eq!(selfdev, None);
    assert_eq!(target_session_id, None);
    assert!(!require_live);
    assert_eq!(client_instance_id, None);
    assert!(!client_has_local_history);
    assert!(!allow_session_takeover);
    assert!(!crash_on_disconnect);
    assert!(!continue_on_disconnect);
    assert!(terminal_env.is_empty());
    Ok(())
}

#[test]
fn test_resume_session_defaults_sync_flags() -> Result<()> {
    let json = r#"{"type":"resume_session","id":92,"session_id":"sess_resume"}"#;
    let decoded = parse_request_json(json)?;
    let Request::ResumeSession {
        id,
        session_id,
        client_instance_id,
        client_has_local_history,
        allow_session_takeover,
        client_name: _,
    } = decoded
    else {
        return Err(anyhow!("expected ResumeSession"));
    };
    assert_eq!(id, 92);
    assert_eq!(session_id, "sess_resume");
    assert_eq!(client_instance_id, None);
    assert!(!client_has_local_history);
    assert!(!allow_session_takeover);
    Ok(())
}

#[test]
fn test_resume_all_sessions_request_roundtrip() -> Result<()> {
    let req = Request::ResumeAllSessions { id: 451 };
    let json = serde_json::to_string(&req)?;
    assert!(json.contains("\"type\":\"resume_all_sessions\""));
    let decoded = parse_request_json(&json)?;
    let Request::ResumeAllSessions { id } = decoded else {
        return Err(anyhow!("expected ResumeAllSessions"));
    };
    assert_eq!(id, 451);
    Ok(())
}

#[test]
fn test_resume_all_result_event_roundtrip() -> Result<()> {
    let event = ServerEvent::ResumeAllResult {
        id: 451,
        resumed: 2,
        skipped: 1,
        resumed_sessions: vec!["fox".to_string(), "owl".to_string()],
        message: "Resuming 2 interrupted sessions: fox, owl.".to_string(),
    };
    let json = serde_json::to_string(&event)?;
    assert!(json.contains("\"type\":\"resume_all_result\""));
    let decoded = parse_event_json(&json)?;
    let ServerEvent::ResumeAllResult {
        id,
        resumed,
        skipped,
        resumed_sessions,
        message,
    } = decoded
    else {
        return Err(anyhow!("expected ResumeAllResult"));
    };
    assert_eq!(id, 451);
    assert_eq!(resumed, 2);
    assert_eq!(skipped, 1);
    assert_eq!(resumed_sessions, vec!["fox".to_string(), "owl".to_string()]);
    assert_eq!(message, "Resuming 2 interrupted sessions: fox, owl.");
    Ok(())
}

#[test]
fn test_message_request_roundtrip_preserves_images_video_and_system_reminder() -> Result<()> {
    let req = Request::Message {
        id: 88,
        jarvis_voice: false,
        content: "inspect this".to_string(),
        images: vec![
            ("image/png".to_string(), "AAA".to_string()),
            ("image/jpeg".to_string(), "BBB".to_string()),
            ("video/webm".to_string(), "GkXfow==".to_string()),
        ],
        system_reminder: Some("be concise".to_string()),
        active_skill: Some("verification".to_string()),
        no_reply: true,
        typed: None,
    };
    let json = serde_json::to_string(&req)?;
    let decoded = parse_request_json(&json)?;
    let Request::Message {
        id,
        jarvis_voice: false,
        content,
        images,
        system_reminder,
        active_skill,
        no_reply,
        ..
    } = decoded
    else {
        return Err(anyhow!("expected Message"));
    };
    assert_eq!(id, 88);
    assert_eq!(content, "inspect this");
    assert_eq!(images.len(), 3);
    assert_eq!(images[0].0, "image/png");
    assert_eq!(images[1].0, "image/jpeg");
    assert_eq!(images[2], ("video/webm".into(), "GkXfow==".into()));
    assert_eq!(system_reminder.as_deref(), Some("be concise"));
    assert_eq!(active_skill.as_deref(), Some("verification"));
    assert!(no_reply);
    Ok(())
}

#[test]
fn test_provider_guardrail_event_roundtrip() -> Result<()> {
    let event = ServerEvent::ProviderGuardrail {
        stop_reason: Some("refusal".to_string()),
        message: "Provider guardrail stopped the response".to_string(),
    };
    let json = encode_event(&event);
    assert!(json.contains("\"type\":\"provider_guardrail\""));
    let decoded = parse_event_json(json.trim())?;
    let ServerEvent::ProviderGuardrail {
        stop_reason,
        message,
    } = decoded
    else {
        return Err(anyhow!("expected ProviderGuardrail event"));
    };
    assert_eq!(stop_reason.as_deref(), Some("refusal"));
    assert_eq!(message, "Provider guardrail stopped the response");

    // stop_reason is optional on the wire.
    let decoded = parse_event_json(r#"{"type":"provider_guardrail","message":"blocked"}"#)?;
    let ServerEvent::ProviderGuardrail { stop_reason, .. } = decoded else {
        return Err(anyhow!("expected ProviderGuardrail event"));
    };
    assert!(stop_reason.is_none());
    Ok(())
}

#[test]
fn test_message_end_carries_provider_stop_reason() -> Result<()> {
    // `max_tokens` is the only signal that the output budget truncated a turn.
    // Dropping it made a truncated benchmark run look like a clean one, so the
    // reason must survive the wire round trip.
    let event = ServerEvent::MessageEnd {
        stop_reason: Some("max_tokens".to_string()),
    };
    let json = encode_event(&event);
    assert!(json.contains("\"type\":\"message_end\""));
    assert!(json.contains("\"stop_reason\":\"max_tokens\""));

    let decoded = parse_event_json(json.trim())?;
    let ServerEvent::MessageEnd { stop_reason } = decoded else {
        return Err(anyhow!("expected MessageEnd event"));
    };
    assert_eq!(stop_reason.as_deref(), Some("max_tokens"));

    // Older producers omit the field entirely, which must still decode.
    let decoded = parse_event_json(r#"{"type":"message_end"}"#)?;
    let ServerEvent::MessageEnd { stop_reason } = decoded else {
        return Err(anyhow!("expected MessageEnd event"));
    };
    assert!(stop_reason.is_none());

    // A reasonless end-of-turn must not add noise to the wire.
    let json = encode_event(&ServerEvent::MessageEnd { stop_reason: None });
    assert!(!json.contains("stop_reason"), "unexpected field: {json}");
    Ok(())
}

#[test]
fn test_native_ssh_pong_capability_is_backward_compatible() -> Result<()> {
    let legacy: ServerEvent = serde_json::from_str(r#"{"type":"pong","id":7}"#)?;
    assert!(matches!(
        legacy,
        ServerEvent::Pong {
            id: 7,
            native_ssh_protocol: None,
            ..
        }
    ));
    let modern = ServerEvent::Pong {
        id: 7,
        native_ssh_protocol: Some(1),
        capabilities: vec!["session_tools".into()],
        user_connected_session_ids: None,
        user_connected_session_dirs: None,
    };
    let json = serde_json::to_value(&modern)?;
    assert_eq!(json["native_ssh_protocol"], 1);
    assert!(matches!(
        serde_json::from_value::<ServerEvent>(json)?,
        ServerEvent::Pong {
            id: 7,
            native_ssh_protocol: Some(1),
            ..
        }
    ));
    assert!(
        serde_json::to_value(&legacy)?
            .get("native_ssh_protocol")
            .is_none()
    );
    Ok(())
}

#[test]
fn tool_input_optional_id_preserves_legacy_wire_format() -> Result<()> {
    let legacy = parse_event_json(r#"{"type":"tool_input","delta":"{"}"#)?;
    assert!(matches!(&legacy, ServerEvent::ToolInput { id: None, delta } if delta == "{"));
    assert_eq!(
        serde_json::to_value(legacy)?,
        serde_json::json!({"type":"tool_input","delta":"{"})
    );
    let keyed = parse_event_json(r#"{"type":"tool_input","id":"a","delta":"{}"}"#)?;
    assert!(
        matches!(&keyed, ServerEvent::ToolInput { id: Some(id), delta } if id == "a" && delta == "{}")
    );
    assert_eq!(
        serde_json::to_value(keyed)?,
        serde_json::json!({"type":"tool_input","id":"a","delta":"{}"})
    );
    Ok(())
}
#[test]
fn subscribe_agent_profile_is_optional_and_roundtrips_by_name() {
    let legacy: Request = serde_json::from_str(r#"{"type":"subscribe","id":17}"#).unwrap();
    assert!(matches!(
        legacy,
        Request::Subscribe {
            agent_profile_name: None,
            ..
        }
    ));
    let request: Request =
        serde_json::from_str(r#"{"type":"subscribe","id":18,"agent_profile_name":"reviewer"}"#)
            .unwrap();
    let value = serde_json::to_value(&request).unwrap();
    assert_eq!(value["agent_profile_name"], "reviewer");
    assert!(
        matches!(request, Request::Subscribe { agent_profile_name: Some(name), .. } if name == "reviewer")
    );
    let value = serde_json::to_value(&legacy).unwrap();
    assert!(value.get("agent_profile_name").is_none());
}

#[test]
fn token_usage_retains_optional_normalized_prompt_and_zero_receipt() -> Result<()> {
    for wire in [
        serde_json::json!({"type":"tokens","input":10,"output":5}),
        serde_json::json!({"type":"tokens","input":200,"output":20,"response_only":true}),
        serde_json::json!({"type":"tokens","input":10,"output":5,"cache_read_input":20,
            "prompt_tokens":30,"pricing":{"status":"metered","nanos":0}}),
        serde_json::json!({"type":"tokens","input":0,"output":0,"prompt_tokens":0,
            "pricing":{"status":"partial"}}),
    ] {
        let event: ServerEvent = serde_json::from_value(wire.clone())?;
        assert_eq!(serde_json::to_value(event)?, wire);
    }
    Ok(())
}

#[test]
fn context_cap_wire_roundtrip() -> Result<()> {
    for effective_budget in [None, Some(90_000)] {
        let mut wire = serde_json::json!({"type": "tokens", "input": 10, "output": 5});
        if let Some(budget) = effective_budget {
            wire["effective_budget"] = serde_json::json!(budget);
        }
        let decoded: ServerEvent = serde_json::from_value(wire)?;
        assert!(
            matches!(decoded, ServerEvent::TokenUsage { effective_budget: actual, .. } if actual == effective_budget)
        );
    }
    for cap in [None, Some(0), Some(100_000)] {
        let request = Request::SetContextCap {
            id: 1971,
            session_id: "s1".into(),
            max_context_tokens: cap,
        };
        let decoded = parse_request_json(&serde_json::to_string(&request)?)?;
        assert_eq!(decoded.id(), 1971);
        assert!(
            matches!(decoded, Request::SetContextCap { max_context_tokens, .. } if max_context_tokens == cap)
        );
        let event = ServerEvent::ContextCapChanged {
            id: 1971,
            session_id: "s1".into(),
            max_context_tokens: cap.filter(|n| *n != 0),
            effective_budget: 90_000,
        };
        let wire = serde_json::to_value(event)?;
        assert_eq!(wire["type"], "context_cap_changed");
        let decoded: ServerEvent = serde_json::from_value(wire)?;
        assert!(matches!(
            decoded,
            ServerEvent::ContextCapChanged {
                effective_budget: 90_000,
                ..
            }
        ));
    }
    Ok(())
}

#[test]
fn subscribe_and_resume_client_name_is_optional_and_compatible() {
    let old: Request = serde_json::from_str(r#"{"type":"subscribe","id":1}"#).unwrap();
    assert!(matches!(
        old,
        Request::Subscribe {
            client_name: None,
            ..
        }
    ));
    let new: Request =
        serde_json::from_str(r#"{"type":"subscribe","id":1,"client_name":"jcode-ios/1.0"}"#)
            .unwrap();
    assert!(
        matches!(new, Request::Subscribe { client_name: Some(ref n), .. } if n == "jcode-ios/1.0")
    );
    let resume: Request = serde_json::from_str(
        r#"{"type":"resume_session","id":2,"session_id":"s","client_name":"jcode-ios/1.0"}"#,
    )
    .unwrap();
    assert!(matches!(
        resume,
        Request::ResumeSession {
            client_name: Some(_),
            ..
        }
    ));
    let json = serde_json::to_string(&old).unwrap();
    assert!(!json.contains("client_name"));
}

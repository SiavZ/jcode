// Purpose: Check full and compacted history, panels, retry errors, agent models and incremental fingerprints.
// Invariants: Old frames retain defaults and iterative history hashes agree with streamed fingerprints.
// Outbound module/file tree:
// crates/jcode-protocol/src/protocol_tests/history_events.rs
// ├── crates/jcode-config-types/src/compaction.rs
// ├── crates/jcode-protocol/src/auth_identity.rs
// ├── crates/jcode-protocol/src/history.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── crates/jcode-protocol/src/protocol_tests.rs
// ├── crates/jcode-protocol/src/transport.rs
// ├── crates/jcode-protocol/src/wire.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-side-panel-types/src/lib.rs
// ├── external: anyhow [test]
// ├── external: serde_json [test]
// └── external: std [test]
use super::*;

#[test]
fn test_history_event_decodes_without_compaction_mode_for_older_servers() -> Result<()> {
    let json = r#"{
            "type":"history",
            "id":1,
            "session_id":"ses_test_123",
            "messages":[],
            "provider_name":"openai",
            "provider_model":"gpt-5.4",
            "available_models":["gpt-5.4"],
            "connection_type":"websocket"
        }"#;
    let decoded = parse_event_json(json)?;
    let ServerEvent::History {
        provider_name,
        provider_model,
        available_models,
        connection_type,
        compaction_mode,
        side_panel,
        agent_model_overrides,
        provider_oauth_email,
        available_service_tiers,
        ..
    } = decoded
    else {
        return Err(anyhow!("wrong event type"));
    };
    assert_eq!(provider_name.as_deref(), Some("openai"));
    assert_eq!(provider_model.as_deref(), Some("gpt-5.4"));
    assert_eq!(available_models, vec!["gpt-5.4"]);
    assert_eq!(connection_type.as_deref(), Some("websocket"));
    assert_eq!(
        compaction_mode,
        jcode_config_types::CompactionMode::Reactive
    );
    assert!(!side_panel.has_pages());
    assert!(agent_model_overrides.is_empty());
    assert!(provider_oauth_email.is_none());
    assert!(available_service_tiers.is_none());
    assert!(!encode_event(&parse_event_json(json)?).contains("available_service_tiers"));
    Ok(())
}

#[test]
fn test_history_available_service_tiers_roundtrip() -> Result<()> {
    for tiers in [vec!["priority".to_string(), "flex".to_string()], Vec::new()] {
        let mut event =
            parse_event_json(r#"{"type":"history","id":1,"session_id":"test","messages":[]}"#)?;
        let ServerEvent::History {
            available_service_tiers,
            ..
        } = &mut event
        else {
            return Err(anyhow!("wrong event type"));
        };
        *available_service_tiers = Some(tiers.clone());
        let wire = encode_event(&event);
        assert!(wire.contains("\"available_service_tiers\":"));
        let ServerEvent::History {
            available_service_tiers,
            ..
        } = parse_event_json(wire.trim())?
        else {
            return Err(anyhow!("wrong event type"));
        };
        assert_eq!(available_service_tiers, Some(tiers));
    }
    Ok(())
}

#[test]
fn test_history_provider_oauth_email_roundtrip_redacts_debug() -> Result<()> {
    let decoded = parse_event_json(
        r#"{"type":"history","id":1,"session_id":"test","messages":[],"provider_oauth_email":"selected@example.test"}"#,
    )?;
    assert!(!format!("{decoded:?}").contains("selected@example.test"));
    let wire = encode_event(&decoded);
    assert!(wire.contains("\"provider_oauth_email\":\"selected@example.test\""));
    let ServerEvent::History {
        provider_oauth_email: Some(email),
        ..
    } = parse_event_json(wire.trim())?
    else {
        return Err(anyhow!("identity missing"));
    };
    assert_eq!(email.as_str(), "selected@example.test");
    assert_eq!(email.into_string(), "selected@example.test");
    Ok(())
}

#[test]
fn test_history_event_roundtrip_preserves_side_panel_snapshot() -> Result<()> {
    let event = ServerEvent::History {
        messages_base_count: None,
        images_unchanged: false,
        id: 101,
        session_id: "ses_test_456".to_string(),
        messages: vec![HistoryMessage {
            response_stats: None,
            role: "assistant".to_string(),
            content: "hello".to_string(),
            tool_calls: None,
            tool_data: None,
        }],
        images: Vec::new(),
        provider_name: Some("openai".to_string()),
        provider_model: Some("gpt-5.4".to_string()),
        available_models: vec!["gpt-5.4".to_string()],
        available_model_routes: Vec::new(),
        available_service_tiers: None,
        mcp_servers: Vec::new(),
        skills: Vec::new(),
        total_tokens: Some((123, 45)),
        token_usage_totals: Some(TokenUsageTotals {
            cache_prompt_tokens: Some(130),
            messages_with_token_usage: 2,
            metered_cost_nanos: Some(123_456),
            partial: false,
            input_tokens: 123,
            output_tokens: 45,
            cache_reported_input_tokens: 100,
            cache_read_input_tokens: 80,
            cache_creation_input_tokens: 10,
        }),
        all_sessions: Vec::new(),
        client_count: None,
        is_canary: None,
        reload_recovery: None,
        server_version: None,
        server_name: None,
        server_icon: None,
        server_has_update: None,
        was_interrupted: None,
        connection_type: Some("websocket".to_string()),
        status_detail: None,
        upstream_provider: None,
        resolved_credential: None,
        provider_oauth_email: None,
        provider_oauth_account_label: None,
        reasoning_effort: None,
        service_tier: None,
        account_labels: Vec::new(),
        subagent_model: None,
        gateway_route: None,
        agent_model_overrides: Default::default(),
        autoreview_enabled: None,
        autojudge_enabled: None,
        compaction_mode: jcode_config_types::CompactionMode::Reactive,
        activity: None,
        applets: Default::default(),
        side_panel: jcode_side_panel_types::SidePanelSnapshot {
            focus_revision: 0,
            focused_page_id: Some("page-1".to_string()),
            pages: vec![jcode_side_panel_types::SidePanelPage {
                id: "page-1".to_string(),
                title: "Notes".to_string(),
                file_path: "/tmp/notes.md".to_string(),
                format: jcode_side_panel_types::SidePanelPageFormat::Markdown,
                pdf_data: None,
                source: jcode_side_panel_types::SidePanelPageSource::Managed,
                content: "# Notes".to_string(),
                updated_at_ms: 42,
            }],
        },
    };
    let json = encode_event(&event);
    let decoded = parse_event_json(json.trim())?;
    let ServerEvent::History {
        id,
        side_panel,
        messages,
        provider_name,
        provider_model,
        total_tokens,
        token_usage_totals,
        ..
    } = decoded
    else {
        return Err(anyhow!("expected History event"));
    };
    assert_eq!(id, 101);
    assert_eq!(provider_name.as_deref(), Some("openai"));
    assert_eq!(provider_model.as_deref(), Some("gpt-5.4"));
    assert_eq!(total_tokens, Some((123, 45)));
    assert_eq!(
        token_usage_totals.map(|totals| totals.cache_read_input_tokens),
        Some(80)
    );
    assert_eq!(messages.len(), 1);
    assert_eq!(side_panel.focused_page_id.as_deref(), Some("page-1"));
    assert_eq!(side_panel.pages.len(), 1);
    assert_eq!(side_panel.pages[0].title, "Notes");
    assert_eq!(side_panel.pages[0].content, "# Notes");
    Ok(())
}

#[test]
fn test_compacted_history_event_roundtrip() -> Result<()> {
    let event = ServerEvent::CompactedHistory {
        id: 77,
        session_id: "ses_compact_123".to_string(),
        messages: vec![HistoryMessage {
            response_stats: None,
            role: "assistant".to_string(),
            content: "older response".to_string(),
            tool_calls: None,
            tool_data: None,
        }],
        images: Vec::new(),
        compacted_total: 128,
        compacted_visible: 64,
        compacted_remaining: 64,
        compacted_hidden_prompts: 3,
    };
    let json = encode_event(&event);
    assert!(json.contains("\"type\":\"compacted_history\""));
    let decoded = parse_event_json(json.trim())?;
    let ServerEvent::CompactedHistory {
        id,
        session_id,
        messages,
        compacted_total,
        compacted_visible,
        compacted_remaining,
        ..
    } = decoded
    else {
        return Err(anyhow!("expected CompactedHistory event"));
    };
    assert_eq!(id, 77);
    assert_eq!(session_id, "ses_compact_123");
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].content, "older response");
    assert_eq!(compacted_total, 128);
    assert_eq!(compacted_visible, 64);
    assert_eq!(compacted_remaining, 64);
    Ok(())
}

#[test]
fn test_side_panel_state_event_roundtrip() -> Result<()> {
    let event = ServerEvent::SidePanelState {
        snapshot: jcode_side_panel_types::SidePanelSnapshot {
            focus_revision: 0,
            focused_page_id: Some("page-1".to_string()),
            pages: vec![jcode_side_panel_types::SidePanelPage {
                id: "page-1".to_string(),
                title: "Notes".to_string(),
                file_path: "/tmp/notes.md".to_string(),
                format: jcode_side_panel_types::SidePanelPageFormat::Markdown,
                pdf_data: None,
                source: jcode_side_panel_types::SidePanelPageSource::Managed,
                content: "updated".to_string(),
                updated_at_ms: 99,
            }],
        },
    };
    let json = encode_event(&event);
    assert!(json.contains("\"type\":\"side_panel_state\""));
    let decoded = parse_event_json(json.trim())?;
    let ServerEvent::SidePanelState { snapshot } = decoded else {
        return Err(anyhow!("expected SidePanelState event"));
    };
    assert_eq!(snapshot.focused_page_id.as_deref(), Some("page-1"));
    assert_eq!(snapshot.pages.len(), 1);
    assert_eq!(snapshot.pages[0].title, "Notes");
    assert_eq!(snapshot.pages[0].content, "updated");
    Ok(())
}

#[test]
fn test_error_event_retry_after_roundtrip() -> Result<()> {
    let event = ServerEvent::Error {
        id: 42,
        message: "rate limited".to_string(),
        retry_after_secs: Some(17),
        server_resumes: false,
    };
    let json = encode_event(&event);
    let decoded = parse_event_json(json.trim())?;
    let ServerEvent::Error {
        id,
        message,
        retry_after_secs,
        ..
    } = decoded
    else {
        return Err(anyhow!("wrong event type"));
    };
    assert_eq!(id, 42);
    assert_eq!(message, "rate limited");
    assert_eq!(retry_after_secs, Some(17));
    Ok(())
}

#[test]
fn test_error_event_retry_after_back_compat_default() -> Result<()> {
    let json = r#"{"type":"error","id":7,"message":"oops"}"#;
    let decoded = parse_event_json(json)?;
    let ServerEvent::Error {
        id,
        message,
        retry_after_secs,
        ..
    } = decoded
    else {
        return Err(anyhow!("wrong event type"));
    };
    assert_eq!(id, 7);
    assert_eq!(message, "oops");
    assert_eq!(retry_after_secs, None);
    Ok(())
}

#[test]
fn test_agent_models_session_setter_and_response_roundtrip() -> Result<()> {
    let clear = parse_request_json(r#"{"type":"set_agent_model","id":31,"target":"swarm"}"#)?;
    assert!(matches!(clear, Request::SetAgentModel { model: None, .. }));
    assert!(matches!(
        clear,
        Request::SetAgentModel { global: false, .. }
    ));
    let request = Request::SetAgentModel {
        id: 32,
        target: "review".into(),
        model: Some("inherit".into()),
        global: false,
    };
    let encoded = serde_json::to_string(&request)?;
    assert!(
        !encoded.contains("global"),
        "session updates keep the old wire shape"
    );
    let decoded = parse_request_json(&encoded)?;
    assert!(
        matches!(decoded, Request::SetAgentModel { model: Some(model), .. } if model == "inherit")
    );
    let global = Request::SetAgentModel {
        id: 33,
        target: "swarm".into(),
        model: Some("server-default".into()),
        global: true,
    };
    let decoded = parse_request_json(&serde_json::to_string(&global)?)?;
    assert!(matches!(
        decoded,
        Request::SetAgentModel { global: true, .. }
    ));
    let event = ServerEvent::AgentModelsChanged {
        id: 32,
        session_id: "session-a".into(),
        overrides: std::collections::BTreeMap::from([("review".into(), "inherit".into())]),
    };
    let decoded = parse_event_json(encode_event(&event).trim())?;
    assert!(
        matches!(decoded, ServerEvent::AgentModelsChanged { session_id, overrides, .. }
        if session_id == "session-a" && overrides.get("review").map(String::as_str) == Some("inherit"))
    );
    Ok(())
}

#[test]
fn history_prefix_fingerprint_is_stable_and_streaming_consistent() {
    let message = |role: &str, content: &str| HistoryMessage {
        response_stats: None,
        role: role.to_string(),
        content: content.to_string(),
        tool_calls: None,
        tool_data: None,
    };
    let messages = [message("user", "hi"), message("assistant", "hello")];
    let whole =
        crate::history_prefix_fingerprint(messages.iter().map(crate::HistoryMessageRef::from));
    // Pinned value: client and server may run different builds, so the
    // fingerprint must never depend on process state or hasher seeds.
    assert_eq!(whole, 0x3396_f126_1f30_6a9e, "got {whole:#x}");
    let mut streaming = crate::HistoryFingerprinter::default();
    streaming.push((&messages[0]).into());
    let first = streaming.finish();
    streaming.push((&messages[1]).into());
    assert_eq!(streaming.finish(), whole);
    assert_eq!(streaming.base().count, 2);
    assert_ne!(first, whole);
    // Field boundaries must not alias.
    let shifted = [message("user", "hia"), message("ssistant", "hello")];
    assert_ne!(
        crate::history_prefix_fingerprint(shifted.iter().map(crate::HistoryMessageRef::from)),
        whole
    );
}

#[test]
fn history_delta_fields_are_backward_compatible() {
    let event: ServerEvent =
        serde_json::from_str(r#"{"type":"history","id":1,"session_id":"s","messages":[]}"#)
            .expect("legacy History without messages_base_count");
    let ServerEvent::History {
        messages_base_count,
        ..
    } = event
    else {
        panic!("expected history");
    };
    assert_eq!(messages_base_count, None);
}

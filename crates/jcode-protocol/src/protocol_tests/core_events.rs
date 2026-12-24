// Purpose: Check provider identity, model context, soft interrupts, history bases and auth invalidation on old and current frames.
// Invariants: Retain optional defaults, account scoping and OAuth debug redaction.
// Outbound module/file tree:
// crates/jcode-protocol/src/protocol_tests/core_events.rs
// ├── crates/jcode-protocol/src/auth_identity.rs
// ├── crates/jcode-protocol/src/history.rs
// ├── crates/jcode-protocol/src/protocol_tests.rs
// ├── crates/jcode-protocol/src/transport.rs
// ├── crates/jcode-protocol/src/wire.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── external: anyhow [test]
// └── external: serde_json [test]
use super::*;

#[test]
fn provider_oauth_account_label_defaults_and_roundtrips() -> Result<()> {
    for legacy in [
        r#"{"type":"history","id":1,"session_id":"test","messages":[]}"#,
        r#"{"type":"model_changed","id":1,"model":"test"}"#,
    ] {
        for label in [None, Some("work"), Some("personal-α")] {
            let mut value: serde_json::Value = serde_json::from_str(legacy)?;
            if let Some(label) = label {
                value["provider_oauth_account_label"] = label.into();
            }
            let event = parse_event_json(&value.to_string())?;
            let actual = match &event {
                ServerEvent::History {
                    provider_oauth_account_label,
                    ..
                }
                | ServerEvent::ModelChanged {
                    provider_oauth_account_label,
                    ..
                } => provider_oauth_account_label.as_deref(),
                _ => return Err(anyhow!("wrong event type")),
            };
            assert_eq!(actual, label);
            let wire = encode_event(&event);
            let encoded: serde_json::Value = serde_json::from_str(wire.trim())?;
            assert_eq!(
                encoded["provider_oauth_account_label"],
                serde_json::json!(label)
            );
            let decoded = parse_event_json(wire.trim())?;
            match decoded {
                ServerEvent::History {
                    provider_oauth_account_label,
                    ..
                }
                | ServerEvent::ModelChanged {
                    provider_oauth_account_label,
                    ..
                } => {
                    assert_eq!(provider_oauth_account_label.as_deref(), label);
                }
                _ => return Err(anyhow!("wrong event type")),
            }
        }
    }
    Ok(())
}

/// The server resolves the real window and reports it here. A remote client
/// cannot derive it itself: its provider is an inert placeholder with no model
/// catalog, and the static resolver has no entry for a model it does not
/// recognise, so without this field the panel shows the generic default.
#[test]
fn test_model_changed_roundtrip_carries_context_window() -> Result<()> {
    let event = ServerEvent::ModelChanged {
        route_selection: None,
        id: 7,
        model: "auto/included".to_string(),
        provider_name: Some("OmniRouteV2".to_string()),
        context_window: Some(1_310_720),
        error: None,
        resolved_credential: None,
        provider_oauth_email: None,
        provider_oauth_account_label: None,
        reasoning_effort: None,
    };
    let json = encode_event(&event);
    assert!(
        json.contains("\"context_window\":1310720"),
        "window must reach the wire: {json}"
    );
    let decoded = parse_event_json(json.trim())?;
    let ServerEvent::ModelChanged { context_window, .. } = decoded else {
        return Err(anyhow!("wrong event type"));
    };
    assert_eq!(context_window, Some(1_310_720));
    Ok(())
}

/// An older server omits the field. It must not appear on the wire, and the
/// client must read it as unknown rather than as a number, so a missing value can
/// never be mistaken for a real one.
#[test]
fn test_model_changed_without_context_window_stays_absent() -> Result<()> {
    let event = ServerEvent::ModelChanged {
        route_selection: None,
        id: 3,
        model: "m".to_string(),
        provider_name: None,
        context_window: None,
        error: None,
        resolved_credential: None,
        provider_oauth_email: None,
        provider_oauth_account_label: None,
        reasoning_effort: None,
    };
    let json = encode_event(&event);
    assert!(!json.contains("provider_oauth_email"));
    assert!(
        !json.contains("context_window"),
        "unknown window must be omitted, not sent as null: {json}"
    );
    let decoded = parse_event_json(json.trim())?;
    let ServerEvent::ModelChanged { context_window, .. } = decoded else {
        return Err(anyhow!("wrong event type"));
    };
    assert_eq!(context_window, None);
    Ok(())
}

#[test]
fn test_model_changed_oauth_identity_legacy_and_redaction() -> Result<()> {
    let legacy = parse_event_json(r#"{"type":"model_changed","id":0,"model":"test"}"#)?;
    assert!(!encode_event(&legacy).contains("provider_oauth_email"));
    let event = parse_event_json(
        r#"{"type":"model_changed","id":0,"model":"test","provider_oauth_email":"effective@example.test"}"#,
    )?;
    assert!(!format!("{event:?}").contains("effective@example.test"));
    let ServerEvent::ModelChanged {
        provider_oauth_email: Some(email),
        ..
    } = parse_event_json(encode_event(&event).trim())?
    else {
        return Err(anyhow!("identity missing"));
    };
    assert_eq!(email.as_str(), "effective@example.test");
    Ok(())
}

#[test]
fn test_request_roundtrip() -> Result<()> {
    let req = Request::Message {
        id: 1,
        jarvis_voice: false,
        content: "hello".to_string(),
        images: vec![],
        system_reminder: None,
        active_skill: Some("verification".to_string()),
        no_reply: false,
        typed: None,
    };
    let json = serde_json::to_string(&req)?;
    let decoded = parse_request_json(&json)?;
    assert_eq!(decoded.id(), 1);
    Ok(())
}

#[test]
fn test_soft_interrupt_images_roundtrip_and_legacy_default() -> Result<()> {
    let req = Request::SoftInterrupt {
        id: 2,
        jarvis_voice: false,
        content: "look at this".to_string(),
        images: vec![("image/png".to_string(), "ZmFrZQ==".to_string())],
        urgent: true,
        client_id: None,
    };
    let json = serde_json::to_string(&req)?;
    let decoded = parse_request_json(&json)?;
    let Request::SoftInterrupt {
        content,
        images,
        urgent,
        ..
    } = decoded
    else {
        return Err(anyhow!("wrong request type"));
    };
    assert_eq!(content, "look at this");
    assert_eq!(
        images,
        vec![("image/png".to_string(), "ZmFrZQ==".to_string())]
    );
    assert!(urgent);

    let legacy = r#"{"type":"soft_interrupt","id":3,"content":"legacy","urgent":false}"#;
    let decoded = parse_request_json(legacy)?;
    let Request::SoftInterrupt { images, .. } = decoded else {
        return Err(anyhow!("wrong legacy request type"));
    };
    assert!(images.is_empty());
    Ok(())
}

#[test]
fn test_soft_interrupt_ids_wire_shape_and_legacy_defaults() -> Result<()> {
    let req = Request::SoftInterrupt {
        id: 4,
        jarvis_voice: false,
        content: "steer".to_string(),
        images: Vec::new(),
        urgent: false,
        client_id: Some("f1".to_string()),
    };
    assert_eq!(
        serde_json::to_string(&req)?,
        r#"{"type":"soft_interrupt","id":4,"content":"steer","urgent":false,"client_id":"f1"}"#
    );
    let legacy = parse_request_json(r#"{"type":"soft_interrupt","id":5,"content":"x"}"#)?;
    assert!(matches!(
        legacy,
        Request::SoftInterrupt {
            client_id: None,
            ..
        }
    ));

    let cancel_all = parse_request_json(r#"{"type":"cancel_soft_interrupts","id":6}"#)?;
    assert!(matches!(
        cancel_all,
        Request::CancelSoftInterrupts {
            client_ids: None,
            ..
        }
    ));
    let cancel_some = Request::CancelSoftInterrupts {
        id: 7,
        client_ids: Some(vec!["f1".to_string()]),
    };
    assert_eq!(
        serde_json::to_string(&cancel_some)?,
        r#"{"type":"cancel_soft_interrupts","id":7,"client_ids":["f1"]}"#
    );

    // An injection without ids keeps the pre-#1778 wire shape exactly.
    let injected = ServerEvent::SoftInterruptInjected {
        content: "a".to_string(),
        display_role: None,
        point: "D".to_string(),
        tools_skipped: None,
        client_ids: Vec::new(),
    };
    assert_eq!(
        serde_json::to_string(&injected)?,
        r#"{"type":"soft_interrupt_injected","content":"a","point":"D"}"#
    );
    let with_ids: ServerEvent = serde_json::from_str(
        r#"{"type":"soft_interrupt_injected","content":"a","point":"B","client_ids":["f1","f2"]}"#,
    )?;
    assert!(matches!(
        with_ids,
        ServerEvent::SoftInterruptInjected { client_ids, .. } if client_ids == ["f1", "f2"]
    ));
    Ok(())
}

#[test]
fn test_compacted_history_request_roundtrip() -> Result<()> {
    let req = Request::GetCompactedHistory {
        id: 7,
        recent_history: false,
        visible_messages: 64,
    };
    let json = serde_json::to_string(&req)?;
    assert!(json.contains("\"type\":\"get_compacted_history\""));
    let decoded = parse_request_json(&json)?;
    assert_eq!(decoded.id(), 7);
    let Request::GetCompactedHistory {
        visible_messages, ..
    } = decoded
    else {
        return Err(anyhow!("wrong request type"));
    };
    assert_eq!(visible_messages, 64);
    Ok(())
}

#[test]
fn recent_history_schema_is_opt_in_and_legacy_compatible() -> Result<()> {
    let legacy: crate::HistoryBase = serde_json::from_str(r#"{"count":0,"fingerprint":0}"#)?;
    assert_eq!(legacy.recent_messages, None);
    assert!(!serde_json::to_string(&legacy)?.contains("recent_messages"));
    let recent = crate::HistoryBase::recent(128);
    assert_eq!(recent.count, 0);
    assert_eq!(recent.fingerprint, 0);
    assert_eq!(recent.images_fingerprint, None);
    let decoded: crate::HistoryBase = serde_json::from_str(&serde_json::to_string(&recent)?)?;
    assert_eq!(decoded.recent_messages, Some(128));
    let legacy =
        parse_request_json(r#"{"type":"get_compacted_history","id":1,"visible_messages":64}"#)?;
    assert!(matches!(
        legacy,
        Request::GetCompactedHistory {
            recent_history: false,
            ..
        }
    ));
    let recent = parse_request_json(
        r#"{"type":"get_compacted_history","id":1,"visible_messages":192,"recent_history":true}"#,
    )?;
    assert!(matches!(
        recent,
        Request::GetCompactedHistory {
            recent_history: true,
            visible_messages: 192,
            ..
        }
    ));
    Ok(())
}

#[test]
fn test_notify_auth_changed_provider_hint_is_optional() -> Result<()> {
    let legacy = r#"{"type":"notify_auth_changed","id":9}"#;
    let decoded = parse_request_json(legacy)?;
    let Request::NotifyAuthChanged {
        id,
        provider,
        auth,
        prefer_strongest,
    } = decoded
    else {
        return Err(anyhow!("wrong request type"));
    };
    assert_eq!(id, 9);
    assert_eq!(provider, None);
    assert_eq!(auth, None);
    assert!(!prefer_strongest);

    let req = Request::NotifyAuthChanged {
        id: 10,
        provider: Some("azure-openai".to_string()),
        auth: None,
        prefer_strongest: true,
    };
    let json = serde_json::to_string(&req)?;
    assert!(json.contains("\"provider\":\"azure-openai\""));
    assert!(json.contains("\"prefer_strongest\":true"));
    let decoded = parse_request_json(&json)?;
    let Request::NotifyAuthChanged {
        id,
        provider,
        auth,
        prefer_strongest,
    } = decoded
    else {
        return Err(anyhow!("wrong request type"));
    };
    assert_eq!(id, 10);
    assert_eq!(provider.as_deref(), Some("azure-openai"));
    assert_eq!(auth, None);
    assert!(prefer_strongest);
    Ok(())
}

#[test]
fn test_invalidate_openai_usage_roundtrip_pins_account_scope() -> Result<()> {
    for account_label in [None, Some("reset-target".to_string())] {
        let request = Request::InvalidateOpenAiUsage {
            id: 41,
            account_label: account_label.clone(),
        };
        let json = serde_json::to_string(&request)?;
        assert!(json.contains("\"type\":\"invalidate_openai_usage\""));
        let decoded = parse_request_json(&json)?;
        assert_eq!(decoded.id(), 41);
        let Request::InvalidateOpenAiUsage {
            account_label: decoded_label,
            ..
        } = decoded
        else {
            return Err(anyhow!("wrong request type"));
        };
        assert_eq!(decoded_label, account_label);
    }
    Ok(())
}

#[test]
fn test_notify_auth_changed_typed_auth_payload_roundtrip() -> Result<()> {
    let req = Request::NotifyAuthChanged {
        id: 11,
        provider: Some("cerebras".to_string()),
        auth: Some(AuthChanged {
            credential_source: Some(AuthCredentialSource::ApiKeyFile),
            auth_method: Some(AuthMethod::RemoteTuiPasteApiKey),
            expected_runtime: Some(RuntimeProviderKey::new("openai-compatible")),
            expected_catalog_namespace: Some(CatalogNamespace::new("cerebras")),
            ..AuthChanged::new("cerebras")
        }),
        prefer_strongest: false,
    };
    let json = serde_json::to_string(&req)?;
    assert!(json.contains("\"provider\":\"cerebras\""));
    assert!(json.contains("\"auth_method\":\"remote_tui_paste_api_key\""));
    assert!(json.contains("\"expected_runtime\":\"openai-compatible\""));
    assert!(json.contains("\"expected_catalog_namespace\":\"cerebras\""));

    let decoded = parse_request_json(&json)?;
    let Request::NotifyAuthChanged {
        id,
        provider,
        auth,
        prefer_strongest,
    } = decoded
    else {
        return Err(anyhow!("wrong request type"));
    };
    assert_eq!(id, 11);
    assert_eq!(provider.as_deref(), Some("cerebras"));
    assert!(!prefer_strongest);
    let auth = auth.expect("typed auth payload should roundtrip");
    assert_eq!(auth.provider.as_str(), "cerebras");
    assert_eq!(
        auth.credential_source,
        Some(AuthCredentialSource::ApiKeyFile)
    );
    assert_eq!(auth.auth_method, Some(AuthMethod::RemoteTuiPasteApiKey));
    assert_eq!(
        auth.expected_runtime
            .as_ref()
            .map(RuntimeProviderKey::as_str),
        Some("openai-compatible")
    );
    assert_eq!(
        auth.expected_catalog_namespace
            .as_ref()
            .map(CatalogNamespace::as_str),
        Some("cerebras")
    );
    Ok(())
}

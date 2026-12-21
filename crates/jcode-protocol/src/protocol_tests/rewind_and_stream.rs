// Purpose: Exercise checkpoint restores, session titles, interruptions, connection status and image events.
// Invariants: Keep legacy rewind targets stable and omit cleared titles without losing display titles.
// Outbound module/file tree:
// crates/jcode-protocol/src/protocol_tests/rewind_and_stream.rs
// ├── crates/jcode-protocol/src/protocol_tests.rs
// ├── crates/jcode-protocol/src/transport.rs
// ├── crates/jcode-protocol/src/wire.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── external: anyhow [test]
// └── external: serde_json [test]
use super::*;

#[test]
fn test_rewind_request_roundtrip() -> Result<()> {
    let req = Request::Rewind {
        id: 8,
        message_index: 3,
    };
    let json = serde_json::to_string(&req)?;
    assert!(json.contains("\"type\":\"rewind\""));
    let decoded = parse_request_json(&json)?;
    assert_eq!(decoded.id(), 8);
    let Request::Rewind { message_index, .. } = decoded else {
        return Err(anyhow!("wrong request type"));
    };
    assert_eq!(message_index, 3);
    Ok(())
}

#[test]
fn test_rewind_undo_request_roundtrip() -> Result<()> {
    let req = Request::RewindUndo { id: 9 };
    let json = serde_json::to_string(&req)?;
    assert!(json.contains("\"type\":\"rewind_undo\""));
    let decoded = parse_request_json(&json)?;
    assert_eq!(decoded.id(), 9);
    let Request::RewindUndo { .. } = decoded else {
        return Err(anyhow!("wrong request type"));
    };
    Ok(())
}

#[test]
fn checkpoint_rewind_requests_roundtrip() -> Result<()> {
    let list = parse_request_json(r#"{"type":"list_rewind_checkpoints","id":41}"#)?;
    assert!(matches!(list, Request::ListRewindCheckpoints { id: 41 }));
    assert_eq!(list.id(), 41);
    for mode in [
        RewindMode::ConversationAndFiles,
        RewindMode::ConversationOnly,
        RewindMode::FilesOnly,
    ] {
        let request = Request::RewindCheckpoint {
            id: 42,
            checkpoint_id: "checkpoint-stable-id".into(),
            mode,
        };
        let encoded = serde_json::to_string(&request)?;
        let decoded = parse_request_json(&encoded)?;
        assert_eq!(decoded.id(), 42);
        let Request::RewindCheckpoint {
            checkpoint_id,
            mode: decoded_mode,
            ..
        } = decoded
        else {
            return Err(anyhow!("wrong checkpoint request type"));
        };
        assert_eq!(checkpoint_id, "checkpoint-stable-id");
        assert_eq!(decoded_mode, mode);
    }
    Ok(())
}

#[test]
fn checkpoint_rewind_events_roundtrip() -> Result<()> {
    let checkpoint = RewindCheckpoint {
        target_kind: Default::default(),
        id: "checkpoint-stable-id".into(),
        message_index: 8,
        prompt: "Try a different approach\nwith Unicode: 日本語".into(),
        timestamp: Some("2026-10-22T17:16:53Z".into()),
        can_restore_files: true,
        changed_file_count: 2,
    };
    let event = ServerEvent::RewindCheckpoints {
        id: 41,
        session_id: "session-a".into(),
        checkpoints: vec![checkpoint.clone()],
    };
    let decoded: ServerEvent = serde_json::from_str(&encode_event(&event))?;
    let ServerEvent::RewindCheckpoints {
        id,
        session_id,
        checkpoints,
    } = decoded
    else {
        return Err(anyhow!("wrong checkpoint list event"));
    };
    assert_eq!(id, 41);
    assert_eq!(session_id, "session-a");
    assert_eq!(checkpoints, vec![checkpoint]);

    let result = RewindResult {
        target_kind: Default::default(),
        mode: RewindMode::FilesOnly,
        prompt: "original prompt".into(),
        removed_messages: 0,
        restored_files: 2,
        skipped_files: Vec::new(),
        images: Vec::new(),
    };
    let event = ServerEvent::RewindComplete {
        id: 42,
        session_id: "session-a".into(),
        result: result.clone(),
    };
    let decoded: ServerEvent = serde_json::from_str(&encode_event(&event))?;
    let ServerEvent::RewindComplete {
        id,
        result: decoded_result,
        ..
    } = decoded
    else {
        return Err(anyhow!("wrong checkpoint completion event"));
    };
    assert_eq!(id, 42);
    assert_eq!(decoded_result, result);
    Ok(())
}

#[test]
fn test_rename_session_request_roundtrip() -> Result<()> {
    let req = Request::RenameSession {
        id: 10,
        title: Some("Release planning".to_string()),
    };
    let json = serde_json::to_string(&req)?;
    assert!(json.contains("\"type\":\"rename_session\""));
    assert!(json.contains("\"title\":\"Release planning\""));
    let decoded = parse_request_json(&json)?;
    assert_eq!(decoded.id(), 10);
    let Request::RenameSession { title, .. } = decoded else {
        return Err(anyhow!("wrong request type"));
    };
    assert_eq!(title.as_deref(), Some("Release planning"));
    Ok(())
}

#[test]
fn rewind_target_kind_payloads_preserve_legacy_wire_shape() -> Result<()> {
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
            jcode_session_types::RewindTargetKind::AssistantMessage
        } else {
            jcode_session_types::RewindTargetKind::UserPrompt
        };
        let decoded_checkpoint: RewindCheckpoint = serde_json::from_value(checkpoint.clone())?;
        let decoded_result: RewindResult = serde_json::from_value(result.clone())?;
        assert_eq!(decoded_checkpoint.target_kind, expected_kind);
        assert_eq!(decoded_result.target_kind, expected_kind);
        assert_eq!(serde_json::to_value(decoded_checkpoint)?, checkpoint);
        assert_eq!(serde_json::to_value(decoded_result)?, result);
        for wire in [
            serde_json::json!({"type": "rewind_checkpoints", "id": 41, "session_id": "s1", "checkpoints": [checkpoint]}),
            serde_json::json!({"type": "rewind_complete", "id": 42, "session_id": "s1", "result": result}),
        ] {
            let event = parse_event_json(&wire.to_string())?;
            assert_eq!(
                serde_json::from_str::<serde_json::Value>(&encode_event(&event))?,
                wire
            );
        }
    }
    Ok(())
}

#[test]
fn test_rename_session_clear_request_roundtrip_omits_title() -> Result<()> {
    let req = Request::RenameSession {
        id: 11,
        title: None,
    };
    let json = serde_json::to_string(&req)?;
    assert!(json.contains("\"type\":\"rename_session\""));
    assert!(!json.contains("\"title\""));
    let decoded = parse_request_json(&json)?;
    assert_eq!(decoded.id(), 11);
    let Request::RenameSession { title, .. } = decoded else {
        return Err(anyhow!("wrong request type"));
    };
    assert!(title.is_none());
    Ok(())
}

#[test]
fn test_event_roundtrip() -> Result<()> {
    let event = ServerEvent::TextDelta {
        text: "hello".to_string(),
    };
    let json = encode_event(&event);
    let decoded = parse_event_json(json.trim())?;
    let ServerEvent::TextDelta { text } = decoded else {
        return Err(anyhow!("wrong event type"));
    };
    assert_eq!(text, "hello");
    Ok(())
}

#[test]
fn test_context_message_added_event_roundtrip() -> Result<()> {
    let event = ServerEvent::ContextMessageAdded { id: 42 };
    let json = encode_event(&event);
    assert!(json.contains("\"type\":\"context_message_added\""));
    let decoded = parse_event_json(json.trim())?;
    let ServerEvent::ContextMessageAdded { id } = decoded else {
        return Err(anyhow!("wrong event type"));
    };
    assert_eq!(id, 42);
    Ok(())
}

#[test]
fn test_session_renamed_event_roundtrip() -> Result<()> {
    let event = ServerEvent::SessionRenamed {
        session_id: "sess_123".to_string(),
        title: Some("Release planning".to_string()),
        display_title: "Release planning".to_string(),
    };
    let json = encode_event(&event);
    assert!(json.contains("\"type\":\"session_renamed\""));
    let decoded = parse_event_json(json.trim())?;
    let ServerEvent::SessionRenamed {
        session_id,
        title,
        display_title,
    } = decoded
    else {
        return Err(anyhow!("wrong event type"));
    };
    assert_eq!(session_id, "sess_123");
    assert_eq!(title.as_deref(), Some("Release planning"));
    assert_eq!(display_title, "Release planning");
    Ok(())
}

#[test]
fn test_interrupted_event_decodes_from_json() -> Result<()> {
    let json = r#"{"type":"interrupted"}"#;
    let decoded = parse_event_json(json)?;
    let ServerEvent::Interrupted = decoded else {
        return Err(anyhow!("wrong event type"));
    };
    Ok(())
}

#[test]
fn test_connection_type_event_roundtrip() -> Result<()> {
    use jcode_message_types::cache::{CacheEvidence, WebSocketReset, WirePrefix};
    for cache in [
        None,
        Some(CacheEvidence {
            prefix: Some(WirePrefix::InputChanged { index: 3 }),
            ws_reset: Some(WebSocketReset::PrefixChanged),
        }),
    ] {
        let event = ServerEvent::ConnectionType {
            connection: "websocket".into(),
            cache,
        };
        let json = encode_event(&event);
        assert_eq!(json.contains("\"cache\""), cache.is_some());
        let decoded = parse_event_json(json.trim())?;
        let ServerEvent::ConnectionType {
            connection,
            cache: actual,
        } = decoded
        else {
            return Err(anyhow!("wrong event type"));
        };
        assert_eq!(connection, "websocket");
        assert_eq!(actual, cache);
    }
    Ok(())
}

#[test]
fn test_status_detail_event_roundtrip() -> Result<()> {
    let event = ServerEvent::StatusDetail {
        detail: "reusing websocket".to_string(),
    };
    let json = encode_event(&event);
    let decoded = parse_event_json(json.trim())?;
    let ServerEvent::StatusDetail { detail } = decoded else {
        return Err(anyhow!("wrong event type"));
    };
    assert_eq!(detail, "reusing websocket");
    Ok(())
}

#[test]
fn test_generated_image_event_roundtrip() -> Result<()> {
    let event = ServerEvent::GeneratedImage {
        id: "ig_123".to_string(),
        path: "/tmp/generated.png".to_string(),
        metadata_path: Some("/tmp/generated.json".to_string()),
        output_format: "png".to_string(),
        revised_prompt: Some("A polished image prompt".to_string()),
    };
    let json = encode_event(&event);
    assert!(json.contains("\"type\":\"generated_image\""));
    let decoded = parse_event_json(json.trim())?;
    let ServerEvent::GeneratedImage {
        id,
        path,
        metadata_path,
        output_format,
        revised_prompt,
    } = decoded
    else {
        return Err(anyhow!("wrong event type"));
    };
    assert_eq!(id, "ig_123");
    assert_eq!(path, "/tmp/generated.png");
    assert_eq!(metadata_path.as_deref(), Some("/tmp/generated.json"));
    assert_eq!(output_format, "png");
    assert_eq!(revised_prompt.as_deref(), Some("A polished image prompt"));
    Ok(())
}

#[test]
fn test_side_pane_images_event_roundtrip() -> Result<()> {
    let event = ServerEvent::SidePaneImages {
        session_id: "session_active".to_string(),
        images: vec![jcode_session_types::RenderedImage {
            history_message_index: None,
            media_type: "image/png".to_string(),
            data: "base64-data".to_string(),
            label: Some("openclaw.png".to_string()),
            source: jcode_session_types::RenderedImageSource::ToolResult {
                tool_name: "read".to_string(),
            },
            anchor: None,
        }],
    };
    let json = encode_event(&event);
    assert!(json.contains("\"type\":\"side_pane_images\""));
    let decoded = parse_event_json(json.trim())?;
    let ServerEvent::SidePaneImages { session_id, images } = decoded else {
        return Err(anyhow!("wrong event type"));
    };
    assert_eq!(session_id, "session_active");
    assert_eq!(images.len(), 1);
    assert_eq!(images[0].media_type, "image/png");
    assert_eq!(images[0].label.as_deref(), Some("openclaw.png"));
    assert_eq!(
        images[0].source,
        jcode_session_types::RenderedImageSource::ToolResult {
            tool_name: "read".to_string(),
        }
    );
    Ok(())
}

#[test]
fn test_interrupted_event_roundtrip() -> Result<()> {
    let event = ServerEvent::Interrupted;
    let json = encode_event(&event);
    assert!(json.contains("\"type\":\"interrupted\""));
    let decoded = parse_event_json(json.trim())?;
    let ServerEvent::Interrupted = decoded else {
        return Err(anyhow!("wrong event type"));
    };
    Ok(())
}

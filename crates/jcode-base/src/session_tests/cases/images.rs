// Purpose: Check restored image positions, attachment labels and persisted reasoning traces.
// Invariants: Keep prompt ordinals stable across synthetic labels and preserve legacy image boundaries.
// Outbound module/file tree:
// crates/jcode-base/src/session_tests/cases/images.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session/creation.rs
// ├── crates/jcode-base/src/session/messages.rs
// ├── crates/jcode-base/src/session/persistence/load.rs
// ├── crates/jcode-base/src/session/persistence/save.rs
// ├── crates/jcode-base/src/session/render.rs
// ├── crates/jcode-base/src/session/storage_paths.rs
// ├── crates/jcode-base/src/session_tests/mod.rs
// ├── external: anyhow [test]
// ├── external: chrono [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tempfile [test]
use super::*;

#[test]
fn test_render_messages_and_images_share_tool_resolution_and_labels() {
    let mut session = Session::create_with_id(
        "session_render_bundle_test".to_string(),
        None,
        Some("render bundle test".to_string()),
    );

    session.add_message(
        Role::Assistant,
        vec![
            ContentBlock::ToolUse {
                id: "tool_img_1".to_string(),
                name: "view_image".to_string(),
                input: serde_json::json!({"file_path": "/tmp/screenshot.png"}),
                thought_signature: None,
            },
            ContentBlock::ToolResult {
                tool_use_id: "tool_img_1".to_string(),
                content: "rendered image".to_string(),
                is_error: None,
            },
            ContentBlock::Image {
                media_type: "image/png".to_string(),
                data: "abcd".to_string(),
            },
            ContentBlock::Text {
                text: "[Attached image associated with the preceding tool result: screenshot.png]"
                    .to_string(),
                cache_control: None,
            },
        ],
    );

    let (rendered, images) = render_messages_and_images(&session);
    // The `[Attached image associated with the preceding tool result: ...]`
    // text block is synthetic image metadata, not a visible message. It must be
    // folded into the image label and never rendered as a (user) message,
    // otherwise it leaks out as a bogus "last prompt".
    assert_eq!(rendered.len(), 1);
    assert_eq!(rendered[0].role, "tool");
    assert_eq!(rendered[0].content, "rendered image");
    assert!(
        !rendered
            .iter()
            .any(|m| m.content.contains("Attached image associated")),
        "attached-image label must not render as its own message"
    );
    assert_eq!(
        rendered[0]
            .tool_data
            .as_ref()
            .map(|tool| tool.name.as_str()),
        Some("view_image")
    );

    assert_eq!(images.len(), 1);
    assert_eq!(images[0].label.as_deref(), Some("screenshot.png"));
    assert_eq!(images[0].media_type, "image/png");
    assert_eq!(
        images[0].source,
        RenderedImageSource::ToolResult {
            tool_name: "view_image".to_string(),
        }
    );
}

#[test]
fn reasoning_trace_survives_session_save_and_load() -> Result<()> {
    let _env_lock = lock_env();
    let temp_home = tempfile::Builder::new()
        .prefix("jcode-reasoning-persist-test-")
        .tempdir()
        .map_err(|e| anyhow!(e))?;
    let _home = EnvVarGuard::set("JCODE_HOME", temp_home.path().as_os_str());

    let session_id = "session_reasoning_trace_roundtrip";
    let mut session = Session::create_with_id(session_id.to_string(), None, None);
    session.append_stored_message(StoredMessage {
        id: "msg_assistant".to_string(),
        role: Role::Assistant,
        content: vec![
            ContentBlock::ReasoningTrace {
                text: "step 1: consider the run loop ordering".to_string(),
            },
            ContentBlock::Text {
                text: "Here is my answer.".to_string(),
                cache_control: None,
            },
        ]
        .into(),
        display_role: None,
        timestamp: Some(Utc::now()),
        tool_duration_ms: None,
        token_usage: None,
    });
    session.save()?;

    // The reasoning must be persisted to the on-disk transcript, not just held
    // in memory, so it can be recalled/debugged after a restart.
    let raw = std::fs::read_to_string(session_path(session_id)?)?;
    assert!(
        raw.contains("reasoning_trace"),
        "transcript should serialize reasoning_trace block"
    );
    assert!(raw.contains("step 1: consider the run loop ordering"));

    let loaded = Session::load(session_id)?;
    let assistant = loaded
        .messages
        .iter()
        .find(|m| m.role == Role::Assistant)
        .ok_or_else(|| anyhow!("assistant message missing after reload"))?;
    let has_trace = assistant.content.iter().any(|b| {
        matches!(
            b,
            ContentBlock::ReasoningTrace { text }
                if text == "step 1: consider the run loop ordering"
        )
    });
    assert!(has_trace, "ReasoningTrace must survive save/load roundtrip");
    Ok(())
}

#[test]
fn test_render_images_anchors_tool_and_user_images() {
    let mut session = Session::create_with_id(
        "session_render_image_anchor_test".to_string(),
        None,
        Some("image anchor test".to_string()),
    );

    // Prompt 0 with a pasted image.
    session.add_message(
        Role::User,
        vec![
            ContentBlock::Image {
                media_type: "image/png".to_string(),
                data: "user-image-data".to_string(),
            },
            ContentBlock::Text {
                text: "look at this".to_string(),
                cache_control: None,
            },
        ],
    );
    // Assistant calls a tool.
    session.add_message(
        Role::Assistant,
        vec![ContentBlock::ToolUse {
            id: "tool-call-1".to_string(),
            name: "read".to_string(),
            input: serde_json::json!({"file_path": "shot.png"}),
            thought_signature: None,
        }],
    );
    // Tool result with an attached image.
    session.add_message(
        Role::User,
        vec![
            ContentBlock::ToolResult {
                tool_use_id: "tool-call-1".to_string(),
                content: "read image".to_string(),
                is_error: None,
            },
            ContentBlock::Image {
                media_type: "image/png".to_string(),
                data: "tool-image-data".to_string(),
            },
        ],
    );

    let (_, images) = render_messages_and_images(&session);
    assert_eq!(images.len(), 2);
    assert_eq!(
        images[0].anchor,
        Some(RenderedImageAnchor::UserPrompt { ordinal: 0 }),
        "pasted user image should anchor to its prompt"
    );
    assert_eq!(
        images[1].anchor,
        Some(RenderedImageAnchor::ToolCall {
            id: "tool-call-1".to_string()
        }),
        "tool image should anchor to its tool call"
    );
}

#[test]
fn test_render_images_attached_label_message_does_not_shift_prompt_ordinals() {
    let mut session = Session::create_with_id(
        "session_render_image_label_ordinal_test".to_string(),
        None,
        Some("image label ordinal test".to_string()),
    );

    // Tool flow that produces a labeled image: the synthetic label text message
    // must not count as a user prompt for anchoring.
    session.add_message(
        Role::Assistant,
        vec![ContentBlock::ToolUse {
            id: "tool-call-2".to_string(),
            name: "read".to_string(),
            input: serde_json::json!({"file_path": "shot.png"}),
            thought_signature: None,
        }],
    );
    session.add_message(
        Role::User,
        vec![
            ContentBlock::ToolResult {
                tool_use_id: "tool-call-2".to_string(),
                content: "read image".to_string(),
                is_error: None,
            },
            ContentBlock::Image {
                media_type: "image/png".to_string(),
                data: "tool-image-data".to_string(),
            },
            ContentBlock::Text {
                text: "[Attached image associated with the preceding tool result: shot.png]"
                    .to_string(),
                cache_control: None,
            },
        ],
    );
    // A real follow-up prompt with an image: must be ordinal 0 (first prompt).
    session.add_message(
        Role::User,
        vec![
            ContentBlock::Image {
                media_type: "image/png".to_string(),
                data: "second-user-image".to_string(),
            },
            ContentBlock::Text {
                text: "and this one".to_string(),
                cache_control: None,
            },
        ],
    );

    let (_, images) = render_messages_and_images(&session);
    assert_eq!(images.len(), 2);
    assert_eq!(images[0].label.as_deref(), Some("shot.png"));
    assert_eq!(
        images[1].anchor,
        Some(RenderedImageAnchor::UserPrompt { ordinal: 0 }),
        "label-only messages must not consume prompt ordinals"
    );
}

#[test]
fn restored_tool_image_boundaries_follow_returned_history_rows() {
    let mut session = Session::create_with_id("image-boundaries".into(), None, None);
    let text = |text: &str| ContentBlock::Text {
        text: text.into(),
        cache_control: None,
    };
    let result = |id: &str| ContentBlock::ToolResult {
        tool_use_id: id.into(),
        content: "read image".into(),
        is_error: None,
    };
    let image = |data: &str| ContentBlock::Image {
        media_type: "image/png".into(),
        data: data.into(),
    };
    session.add_message(Role::User, vec![text("prompt")]);
    session.add_message(
        Role::Assistant,
        vec![
            text("before read"),
            ContentBlock::ToolUse {
                id: "read-1".into(),
                name: "read".into(),
                input: serde_json::json!({}),
                thought_signature: None,
            },
        ],
    );
    session.add_message(
        Role::User,
        vec![
            result("read-1"),
            image("one"),
            image("two"),
            result("read-2"),
            image("three"),
        ],
    );
    session.add_message(Role::Assistant, vec![text("after read")]);
    let (messages, images) = render_messages_and_images(&session);
    assert_eq!(
        messages.iter().map(|m| m.role.as_str()).collect::<Vec<_>>(),
        ["user", "assistant", "tool", "tool", "assistant"]
    );
    assert_eq!(
        images
            .iter()
            .map(|i| i.history_message_index)
            .collect::<Vec<_>>(),
        [Some(3), Some(3), Some(4)]
    );
    assert_eq!(
        messages[images[2].history_message_index.unwrap()].content,
        "after read"
    );
    assert_eq!(
        images[0].anchor,
        Some(RenderedImageAnchor::ToolCall {
            id: "read-1".into()
        })
    );

    // Compaction adds a synthetic notice. Boundaries count returned rows, not
    // stored message indices or user-prompt ordinals.
    session.compaction = Some(
        StoredCompactionState {
            summary_text: "summary".into(),
            openai_encrypted_content: None,
            covers_up_to_turn: 1,
            original_turn_count: 1,
            compacted_count: 1,
        }
        .into(),
    );
    let (messages, images, _) =
        render_messages_and_images_with_compacted_history(&session, usize::MAX);
    assert_eq!(messages[0].role, "system");
    assert_eq!(
        images
            .iter()
            .map(|i| i.history_message_index)
            .collect::<Vec<_>>(),
        [Some(4), Some(4), Some(5)]
    );
}

#[test]
fn restored_tool_image_boundary_can_be_history_end() {
    let mut session = Session::create_with_id("image-tail-boundary".into(), None, None);
    session.add_message(
        Role::User,
        vec![
            ContentBlock::ToolResult {
                tool_use_id: "orphan".into(),
                content: String::new(),
                is_error: None,
            },
            ContentBlock::Image {
                media_type: "image/png".into(),
                data: "image".into(),
            },
        ],
    );
    let (messages, images) = render_messages_and_images(&session);
    assert_eq!(images[0].history_message_index, Some(messages.len()));
}

#[test]
fn rendered_image_history_boundary_is_backward_compatible() {
    let legacy = serde_json::json!({"media_type": "image/png", "data": "bytes", "label": null,
        "source": {"kind": "tool_result", "tool_name": "read"}, "anchor": {"kind": "tool_call", "id": "read-1"}});
    let mut image: RenderedImage = serde_json::from_value(legacy.clone()).unwrap();
    assert_eq!(image.history_message_index, None);
    assert_eq!(serde_json::to_value(&image).unwrap(), legacy);
    image.history_message_index = Some(2);
    let encoded = serde_json::to_value(&image).unwrap();
    assert_eq!(encoded["history_message_index"], 2);
    assert_eq!(
        serde_json::from_value::<RenderedImage>(encoded).unwrap(),
        image
    );
}

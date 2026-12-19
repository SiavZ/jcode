// Purpose: Check generated image attachments, timestamp insertion, prompt boundaries and reasoning replay.
// Invariants: Decode attached bytes and verify that provider replay preserves a readable trace without duplicating signed thinking.
// Outbound module/file tree:
// crates/jcode-base/src/message/tests.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/message/images.rs
// ├── crates/jcode-base/src/message/tests/notifications.rs
// ├── crates/jcode-base/src/message/tests/redaction.rs
// ├── crates/jcode-base/src/message/tests/tools.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── external: anyhow [test]
// ├── external: base64 [test]
// ├── external: chrono [test]
// ├── external: image [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tempfile [test]
use super::*;
use anyhow::{Result, anyhow};
use base64::Engine as _;
use chrono::Utc;

mod notifications;
mod redaction;
mod tools;

#[test]
fn generated_image_visual_context_blocks_attach_safe_image() {
    let dir = tempfile::tempdir().expect("temp dir");
    let image_path = dir.path().join("generated.png");
    ::image::RgbaImage::from_pixel(2, 1, ::image::Rgba([0, 255, 0, 255]))
        .save(&image_path)
        .expect("write png");

    let blocks = generated_image_visual_context_blocks(
        image_path.to_str().expect("utf8 path"),
        Some("/tmp/generated.json"),
        "png",
        Some("a small green generated image"),
    )
    .expect("safe generated image should attach");

    assert_eq!(blocks.len(), 2);
    match &blocks[0] {
        ContentBlock::Text { text, .. } => {
            assert!(text.starts_with("<system-reminder>"));
            assert!(text.contains("attached the image pixels as visual context"));
            assert!(text.contains("a small green generated image"));
        }
        other => panic!("expected text reminder, got {other:?}"),
    }
    match &blocks[1] {
        ContentBlock::Image { media_type, data } => {
            assert_eq!(media_type, "image/png");
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(data)
                .expect("valid base64 image");
            assert!(!bytes.is_empty());
        }
        other => panic!("expected image block, got {other:?}"),
    }
}

#[test]
fn generated_image_rendered_image_uses_inline_tool_anchor() {
    let dir = tempfile::tempdir().expect("temp dir");
    let image_path = dir.path().join("generated.png");
    ::image::RgbaImage::from_pixel(2, 1, ::image::Rgba([0, 255, 0, 255]))
        .save(&image_path)
        .expect("write png");

    let image = generated_image_rendered_image(
        "image_call_123",
        image_path.to_str().expect("utf8 path"),
        "png",
    )
    .expect("generated image should render inline");

    assert_eq!(image.media_type, "image/png");
    assert_eq!(image.label.as_deref(), image_path.to_str());
    assert_eq!(
        image.source,
        jcode_session_types::RenderedImageSource::ToolResult {
            tool_name: GENERATED_IMAGE_TOOL_NAME.to_string(),
        }
    );
    assert_eq!(
        image.anchor,
        Some(jcode_session_types::RenderedImageAnchor::ToolCall {
            id: "image_call_123".to_string(),
        })
    );
    assert!(
        !base64::engine::general_purpose::STANDARD
            .decode(&image.data)
            .expect("valid base64 image")
            .is_empty()
    );
}

#[test]
fn format_timestamp_is_stable_utc_rfc3339() -> Result<()> {
    let ts = chrono::DateTime::parse_from_rfc3339("2025-03-15T02:24:13.250Z")?.with_timezone(&Utc);
    assert_eq!(Message::format_timestamp(&ts), "2025-03-15T02:24:13.250Z");
    Ok(())
}

#[test]
fn with_timestamps_prepends_utc_prefix_to_user_text() -> Result<()> {
    let ts = chrono::DateTime::parse_from_rfc3339("2025-03-15T02:24:03Z")?.with_timezone(&Utc);
    let stamped = Message::with_timestamps(&[Message {
        role: Role::User,
        content: vec![ContentBlock::Text {
            text: "hello".to_string(),
            cache_control: None,
        }]
        .into(),
        timestamp: Some(ts),
        tool_duration_ms: None,
    }]);
    let ContentBlock::Text { text, .. } = &stamped[0].content[0] else {
        return Err(anyhow!(
            "expected text block, got {:?}",
            stamped[0].content[0]
        ));
    };
    assert_eq!(text, "[2025-03-15T02:24:03.000Z] hello");
    Ok(())
}

#[test]
fn with_timestamps_adds_tool_timing_header_with_duration() -> Result<()> {
    let ts = chrono::DateTime::parse_from_rfc3339("2025-03-15T02:24:13Z")?.with_timezone(&Utc);
    let stamped = Message::with_timestamps(&[Message {
        role: Role::User,
        content: vec![ContentBlock::ToolResult {
            tool_use_id: "call_1".to_string(),
            content: "ok".to_string(),
            is_error: None,
        }]
        .into(),
        timestamp: Some(ts),
        tool_duration_ms: Some(3_200),
    }]);
    let ContentBlock::ToolResult { content, .. } = &stamped[0].content[0] else {
        return Err(anyhow!(
            "expected tool result block, got {:?}",
            stamped[0].content[0]
        ));
    };
    assert_eq!(
        content,
        "[tool timing: start=2025-03-15T02:24:09.800Z finish=2025-03-15T02:24:13.000Z duration=3.2s] ok"
    );
    Ok(())
}

#[test]
fn with_timestamps_skips_internal_system_reminders() -> Result<()> {
    let ts = chrono::DateTime::parse_from_rfc3339("2025-03-15T02:24:13Z")?.with_timezone(&Utc);
    let original = Message {
        role: Role::User,
        content: vec![ContentBlock::Text {
            text: "<system-reminder>\ninternal\n</system-reminder>".to_string(),
            cache_control: None,
        }]
        .into(),
        timestamp: Some(ts),
        tool_duration_ms: None,
    };
    let stamped = Message::with_timestamps(std::slice::from_ref(&original));
    let ContentBlock::Text { text, .. } = &stamped[0].content[0] else {
        return Err(anyhow!(
            "expected text block, got {:?}",
            stamped[0].content[0]
        ));
    };
    assert_eq!(text, "<system-reminder>\ninternal\n</system-reminder>");
    Ok(())
}

#[test]
fn ends_with_fresh_user_turn_accepts_plain_user_text() {
    let messages = vec![Message::user("hello")];
    assert!(ends_with_fresh_user_turn(&messages));
}

#[test]
fn ends_with_fresh_user_turn_rejects_trailing_tool_result() {
    let messages = vec![
        Message::user("hello"),
        Message {
            role: Role::Assistant,
            content: vec![ContentBlock::ToolUse {
                id: "call_1".to_string(),
                name: "bash".to_string(),
                input: serde_json::json!({}),
                thought_signature: None,
            }]
            .into(),
            timestamp: Some(Utc::now()),
            tool_duration_ms: None,
        },
        Message::tool_result("call_1", "ok", false),
    ];
    assert!(!ends_with_fresh_user_turn(&messages));
}

#[test]
fn ends_with_fresh_user_turn_skips_internal_system_reminders() {
    let messages = vec![
        Message::user("hello"),
        Message::user("<system-reminder>\ninternal\n</system-reminder>"),
    ];
    assert!(ends_with_fresh_user_turn(&messages));
}

#[test]
fn ends_with_fresh_user_turn_rejects_assistant_tail() {
    let messages = vec![
        Message::user("hello"),
        Message::assistant_text("working on it"),
    ];
    assert!(!ends_with_fresh_user_turn(&messages));
}

#[test]
fn push_reasoning_blocks_always_captures_history() {
    // seal/claude-api (replay disabled) must still persist a history trace.
    let mut blocks = Vec::new();
    push_reasoning_blocks(&mut blocks, "anthropic", "thinking about X", None, false);
    assert_eq!(blocks.len(), 1);
    match &blocks[0] {
        ContentBlock::ReasoningTrace { text } => assert_eq!(text, "thinking about X"),
        other => panic!("expected ReasoningTrace, got {other:?}"),
    }
}

#[test]
fn push_reasoning_blocks_anthropic_signed_replay() {
    let mut blocks = Vec::new();
    push_reasoning_blocks(
        &mut blocks,
        "anthropic",
        "signed thought",
        Some("sig"),
        true,
    );
    // Signed thinking is replayable AND readable, so no extra trace is needed.
    assert_eq!(blocks.len(), 1);
    match &blocks[0] {
        ContentBlock::AnthropicThinking {
            thinking,
            signature,
        } => {
            assert_eq!(thinking, "signed thought");
            assert_eq!(signature, "sig");
        }
        other => panic!("expected AnthropicThinking, got {other:?}"),
    }
}

#[test]
fn push_reasoning_blocks_claude_route_signed_replay() {
    let mut blocks = Vec::new();
    push_reasoning_blocks(&mut blocks, "Claude", "signed thought", Some("sig"), true);
    assert_eq!(blocks.len(), 1);
    match &blocks[0] {
        ContentBlock::AnthropicThinking {
            thinking,
            signature,
        } => {
            assert_eq!(thinking, "signed thought");
            assert_eq!(signature, "sig");
        }
        other => panic!("expected AnthropicThinking, got {other:?}"),
    }
    assert!(crate::provider::stores_reasoning_content_for_context(
        "Claude"
    ));
}

#[test]
fn push_reasoning_blocks_anthropic_unsigned_falls_back_to_trace() {
    let mut blocks = Vec::new();
    // Replay requested but no signature: cannot replay, must still keep history.
    push_reasoning_blocks(&mut blocks, "anthropic", "unsigned thought", None, true);
    assert_eq!(blocks.len(), 1);
    assert!(matches!(blocks[0], ContentBlock::ReasoningTrace { .. }));
}

#[test]
fn push_reasoning_blocks_openai_keeps_readable_trace() {
    let mut blocks = Vec::new();
    // OpenAI native reasoning is encrypted/unreadable, so a readable trace is
    // always added for history regardless of replay setting.
    push_reasoning_blocks(&mut blocks, "openai", "openai reasoning", None, true);
    assert_eq!(blocks.len(), 1);
    match &blocks[0] {
        ContentBlock::ReasoningTrace { text } => assert_eq!(text, "openai reasoning"),
        other => panic!("expected ReasoningTrace, got {other:?}"),
    }
}

#[test]
fn push_reasoning_blocks_openrouter_replay_is_readable() {
    let mut blocks = Vec::new();
    push_reasoning_blocks(&mut blocks, "openrouter", "or reasoning", None, true);
    // OpenRouter stores a readable Reasoning block, which doubles as history.
    assert_eq!(blocks.len(), 1);
    assert!(matches!(blocks[0], ContentBlock::Reasoning { .. }));
}

#[test]
fn push_reasoning_blocks_skips_empty() {
    let mut blocks = Vec::new();
    push_reasoning_blocks(&mut blocks, "anthropic", "", None, false);
    assert!(blocks.is_empty());
}

#[test]
fn reasoning_trace_serde_round_trip() {
    let block = ContentBlock::ReasoningTrace {
        text: "persisted reasoning".to_string(),
    };
    let json = serde_json::to_string(&block).expect("serialize");
    assert!(json.contains("\"type\":\"reasoning_trace\""), "json={json}");
    let parsed: ContentBlock = serde_json::from_str(&json).expect("deserialize");
    match parsed {
        ContentBlock::ReasoningTrace { text } => assert_eq!(text, "persisted reasoning"),
        other => panic!("expected ReasoningTrace, got {other:?}"),
    }
}

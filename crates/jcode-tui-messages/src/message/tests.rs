// Purpose: Check tool hash inputs, runner timing formats, restored messages and desktop transcript previews.
// Invariants: Include tool duration in cache identity while ignoring assistant duration and rejecting unrelated timing text.
// Outbound module/file tree:
// crates/jcode-tui-messages/src/message/tests.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui-messages/src/message/preview.rs
// ├── crates/jcode-tui-messages/src/message/rendered.rs
// └── external: serde_json [test]
use super::*;
use jcode_session_types::RenderedMessage;
use serde_json::json;

fn message_with_input(input: Value) -> DisplayMessage {
    DisplayMessage {
        role: "tool".to_string(),
        content: "content".to_string(),
        tool_calls: vec!["read".to_string()],
        duration_secs: Some(1.0),
        title: Some("Read".to_string()),
        tool_data: Some(ToolCall {
            id: "call-1".to_string(),
            name: "read".to_string(),
            input,
            intent: None,
            thought_signature: None,
        }),
    }
}

#[test]
fn stable_cache_hash_includes_tool_input() {
    let first = message_with_input(json!({ "file_path": "a.rs" }));
    let second = message_with_input(json!({ "file_path": "b.rs" }));
    assert_ne!(first.stable_cache_hash(), second.stable_cache_hash());
}

#[test]
fn stable_cache_hash_tracks_tool_duration_but_ignores_assistant_duration() {
    let mut first = message_with_input(json!({ "file_path": "a.rs" }));
    let mut second = first.clone();
    first.duration_secs = Some(1.0);
    second.duration_secs = Some(9.0);
    assert_ne!(first.stable_cache_hash(), second.stable_cache_hash());
    first.role = "assistant".into();
    second.role = "assistant".into();
    assert_eq!(first.stable_cache_hash(), second.stable_cache_hash());
}

#[test]
fn tool_duration_headers_accept_runner_formats_only() {
    for (value, expected) in [
        ("0ms", 0.0),
        ("73ms", 0.073),
        ("2.4s", 2.4),
        ("1m", 60.0),
        ("1m 4s", 64.0),
    ] {
        let output = format!("[read] [tool timing: start=x finish=y duration={value}] body");
        assert_eq!(
            DisplayMessage::tool_duration_from_output(&output),
            Some(expected)
        );
    }
    for output in [
        "plain output",
        "body [tool timing: duration=2s]",
        "[tool timing: duration=NaNs]",
        "[tool timing: duration=-1s]",
        "[tool timing: duration=infs]",
        "[tool timing: duration=oops]",
    ] {
        assert_eq!(DisplayMessage::tool_duration_from_output(output), None);
    }
}

#[test]
fn tool_duration_restored_metadata_wins_and_missing_stays_unknown() {
    let mut row = RenderedMessage {
        response_stats: None,
        tool_duration_ms: Some(1234),
        role: "tool".into(),
        content: "[tool timing: duration=2s] body".into(),
        tool_calls: vec![],
        tool_data: None,
        stored_index: None,
    };
    assert_eq!(
        DisplayMessage::from_rendered_message(row.clone()).duration_secs,
        Some(1.234)
    );
    row.tool_duration_ms = None;
    assert_eq!(
        DisplayMessage::from_rendered_message(row.clone()).duration_secs,
        Some(2.0)
    );
    row.content = "old result".into();
    assert_eq!(
        DisplayMessage::from_rendered_message(row.clone()).duration_secs,
        None
    );
    row.role = "assistant".into();
    row.tool_duration_ms = Some(1234);
    assert_eq!(
        DisplayMessage::from_rendered_message(row).duration_secs,
        None
    );
}

#[test]
fn rendered_messages_convert_to_display_messages() {
    let rendered = RenderedMessage {
        response_stats: None,
        tool_duration_ms: None,
        role: "assistant".to_string(),
        content: "done".to_string(),
        tool_calls: vec!["read".to_string()],
        tool_data: None,
        stored_index: None,
    };

    let display = DisplayMessage::from_rendered_message(rendered);
    assert_eq!(display.role, "assistant");
    assert_eq!(display.content, "done");
    assert_eq!(display.tool_calls, ["read"]);
    assert!(display.tool_data.is_none());
}

#[test]
fn transcript_preview_lines_share_desktop_labeling() {
    let messages = [
        ("user", " hello\nworld "),
        ("assistant", "this answer is long"),
        ("tool", "ignored when outside the tail"),
    ];

    assert_eq!(
        transcript_preview_lines(
            messages.iter().copied(),
            2,
            11,
            TranscriptPreviewLabels::DESKTOP
        ),
        vec![
            "asst this answer…".to_string(),
            "tool ignored whe…".to_string()
        ]
    );
    assert_eq!(
        latest_user_transcript_preview(messages.iter().copied(), 20),
        Some("hello world".to_string())
    );
}

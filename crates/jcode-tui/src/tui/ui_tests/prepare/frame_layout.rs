// Purpose: Check batch animation, centered rows and cache invalidation between transcript frames.
// Invariants: Refresh changed text and tool data even at equal lengths. Keep structured Markdown positioned consistently before and after streaming.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_tests/prepare/frame_layout.rs
// ├── crates/jcode-batch-types/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/ui_prepare.rs
// ├── crates/jcode-tui/src/tui/ui_tests/mod.rs
// ├── crates/jcode-tui/src/tui/ui_transitions.rs
// ├── external: ratatui [test]
// └── external: serde_json [test]
use super::*;

#[test]
fn test_prepare_messages_live_batch_spinner_advances_between_frames() {
    let batch_progress = crate::bus::BatchProgress {
        session_id: "s".to_string(),
        tool_call_id: "tc".to_string(),
        total: 1,
        completed: 0,
        last_completed: None,
        running: vec![ToolCall {
            id: "batch-1-bash".to_string(),
            name: "bash".to_string(),
            input: serde_json::json!({"command": "sleep 1"}),
            intent: None,
            thought_signature: None,
        }],
        subcalls: vec![crate::bus::BatchSubcallProgress {
            index: 1,
            tool_call: ToolCall {
                id: "batch-1-bash".to_string(),
                name: "bash".to_string(),
                input: serde_json::json!({"command": "sleep 1"}),
                intent: None,
                thought_signature: None,
            },
            state: crate::bus::BatchSubcallState::Running,
        }],
    };

    let first = TestState {
        status: ProcessingStatus::RunningTool("batch".to_string()),
        anim_elapsed: 0.0,
        batch_progress: Some(batch_progress.clone()),
        ..Default::default()
    };
    let second = TestState {
        status: ProcessingStatus::RunningTool("batch".to_string()),
        anim_elapsed: 0.1,
        batch_progress: Some(batch_progress),
        ..Default::default()
    };

    let first_rendered: Vec<String> = prepare::prepare_messages(&first, 100, 20)
        .materialize_all_lines()
        .iter()
        .map(extract_line_text)
        .collect();
    let second_rendered: Vec<String> = prepare::prepare_messages(&second, 100, 20)
        .materialize_all_lines()
        .iter()
        .map(extract_line_text)
        .collect();

    assert!(
        first_rendered
            .iter()
            .any(|line| line.contains("⠋ batch · 0/1 done")),
        "expected first spinner frame in {:?}",
        first_rendered
    );
    assert!(
        second_rendered
            .iter()
            .any(|line| line.contains("⠙ batch · 0/1 done")),
        "expected second spinner frame in {:?}",
        second_rendered
    );
    assert_ne!(
        first_rendered, second_rendered,
        "batch progress should rerender as spinner advances"
    );
}

#[test]
fn test_prepare_messages_live_batch_centered_mode_uses_left_aligned_padding() {
    let _lock = viewport_snapshot_test_lock();
    let _fixture =
        crate::tui::ui::header::scoped_unseen_changelog_entries_override_for_tests(vec![
            "Include batch results for Cargo.toml".into(),
        ]);
    let state = TestState {
        centered_mode: true,
        status: ProcessingStatus::RunningTool("batch".to_string()),
        anim_elapsed: 0.0,
        batch_progress: Some(crate::bus::BatchProgress {
            session_id: "s".to_string(),
            tool_call_id: "tc".to_string(),
            total: 1,
            completed: 0,
            last_completed: None,
            running: vec![ToolCall {
                id: "batch-1-read".to_string(),
                name: "read".to_string(),
                input: serde_json::json!({"file_path": "Cargo.toml"}),
                intent: None,
                thought_signature: None,
            }],
            subcalls: vec![crate::bus::BatchSubcallProgress {
                index: 1,
                tool_call: ToolCall {
                    id: "batch-1-read".to_string(),
                    name: "read".to_string(),
                    input: serde_json::json!({"file_path": "Cargo.toml"}),
                    intent: None,
                    thought_signature: None,
                },
                state: crate::bus::BatchSubcallState::Running,
            }],
        }),
        ..Default::default()
    };

    let prepared = prepare::prepare_messages(&state, 100, 20);
    let batch_lines = live_batch_lines(&prepared);
    for expected in ["batch · 0/1 done", "Cargo.toml"] {
        assert!(
            batch_lines
                .iter()
                .any(|line| extract_line_text(line).contains(expected)),
            "missing {expected:?} in live batch: {batch_lines:?}"
        );
    }
    for line in batch_lines {
        assert_eq!(
            line.alignment,
            Some(Alignment::Left),
            "centered live batch lines should be left-aligned with padding"
        );
        assert!(
            line.spans
                .first()
                .is_some_and(|span| span.content.starts_with(' ')),
            "centered live batch lines should start with padding"
        );
    }
}

#[test]
fn poke_timing_footer_fits_one_narrow_row_and_keeps_the_total() {
    let state = TestState {
        display_messages: vec![DisplayMessage::meta(
            "1m 45s total (2 pokes) · ↑123 ↓456 · 2m ago",
        )],
        ..Default::default()
    };
    let lines = prepare::prepare_messages(&state, 36, 20).materialize_all_lines();
    let footer = lines
        .iter()
        .find(|line| extract_line_text(line).contains("1m 45s total (2 pokes)"))
        .unwrap();
    assert!(footer.width() <= 35);
    assert!(extract_line_text(footer).ends_with('…'), "{footer}");
}

#[test]
fn test_prepare_messages_centers_meta_footer_in_centered_mode() {
    let state = TestState {
        centered_mode: true,
        display_messages: vec![
            DisplayMessage::assistant("Done."),
            DisplayMessage {
                role: "meta".to_string(),
                content: "1.2s · ↑12 ↓34".to_string(),
                tool_calls: vec![],
                duration_secs: None,
                title: None,
                tool_data: None,
            },
        ],
        ..Default::default()
    };

    let prepared = prepare::prepare_messages(&state, 100, 20);
    let prepared_lines = prepared.materialize_all_lines();
    let footer = prepared_lines
        .iter()
        .find(|line| extract_line_text(line).contains("↑12 ↓34"))
        .expect("missing meta footer line");

    assert_eq!(
        footer.alignment,
        Some(Alignment::Center),
        "meta footer should stay centered in centered mode"
    );
}

#[test]
fn test_prepare_messages_recomputes_when_streaming_text_changes_same_length() {
    let first = TestState {
        status: ProcessingStatus::Streaming,
        streaming_text: "alpha".to_string(),
        anim_elapsed: 10.0,
        ..Default::default()
    };
    let second = TestState {
        status: ProcessingStatus::Streaming,
        streaming_text: "omega".to_string(),
        anim_elapsed: 10.0,
        ..Default::default()
    };

    let first_rendered: Vec<String> = prepare::prepare_messages(&first, 80, 20)
        .materialize_all_lines()
        .iter()
        .map(extract_line_text)
        .collect();
    let second_rendered: Vec<String> = prepare::prepare_messages(&second, 80, 20)
        .materialize_all_lines()
        .iter()
        .map(extract_line_text)
        .collect();

    assert!(
        first_rendered.iter().any(|line| line.contains("alpha")),
        "expected first streaming text in {:?}",
        first_rendered
    );
    assert!(
        second_rendered.iter().any(|line| line.contains("omega")),
        "expected second streaming text in {:?}",
        second_rendered
    );
    assert_ne!(
        first_rendered, second_rendered,
        "prepared frame cache should invalidate on same-length streaming text changes"
    );
}

#[test]
fn test_prepare_messages_tool_row_refreshes_after_message_version_bump() {
    let tool_call = ToolCall {
        id: "tool-1".to_string(),
        name: "read".to_string(),
        input: serde_json::json!({"file_path": "src/main.rs"}),
        intent: None,
        thought_signature: None,
    };

    let placeholder = DisplayMessage {
        role: "tool".to_string(),
        content: "pending".to_string(),
        tool_calls: vec![],
        duration_secs: None,
        title: None,
        tool_data: Some(tool_call.clone()),
    };
    let final_message = DisplayMessage {
        role: "tool".to_string(),
        content: "x".repeat(7_600),
        tool_calls: vec![],
        duration_secs: None,
        title: None,
        tool_data: Some(tool_call),
    };

    let first = TestState {
        display_messages: vec![placeholder],
        messages_version: 0,
        ..Default::default()
    };
    let refreshed = TestState {
        display_messages: vec![final_message],
        messages_version: 1,
        ..Default::default()
    };

    let first_rendered: Vec<String> = prepare::prepare_messages(&first, 120, 20)
        .materialize_all_lines()
        .iter()
        .map(extract_line_text)
        .collect();
    let refreshed_rendered: Vec<String> = prepare::prepare_messages(&refreshed, 120, 20)
        .materialize_all_lines()
        .iter()
        .map(extract_line_text)
        .collect();

    assert!(
        first_rendered.iter().any(|line| line.contains("1 tok")),
        "expected initial render to reflect placeholder tool output: {first_rendered:?}"
    );
    assert!(
        refreshed_rendered
            .iter()
            .any(|line| line.contains("1.9k tok")),
        "expected refreshed render to include final tool token badge: {refreshed_rendered:?}"
    );
    assert!(
        refreshed_rendered
            .iter()
            .any(|line| line.contains("✓ read src/main.rs · 1.9k tok")),
        "expected refreshed tool row summary in final render: {refreshed_rendered:?}"
    );
}

#[test]
fn test_prepare_messages_centered_streaming_uses_center_alignment_without_left_padding() {
    let state = TestState {
            centered_mode: true,
            status: ProcessingStatus::Streaming,
            streaming_text: "streaming-block streaming-block streaming-block streaming-block streaming-block streaming-block streaming-block streaming-block".to_string(),
            anim_elapsed: 10.0,
            ..Default::default()
        };

    let prepared = prepare::prepare_messages(&state, 120, 20);
    let prepared_lines = prepared.materialize_all_lines();
    let stream_lines: Vec<&Line<'static>> = prepared_lines
        .iter()
        .filter(|line| extract_line_text(line).contains("streaming-block"))
        .collect();

    assert!(
        stream_lines.len() >= 2,
        "expected wrapped centered streaming lines: {:?}",
        prepared
            .materialize_all_lines()
            .iter()
            .map(extract_line_text)
            .collect::<Vec<_>>()
    );

    for line in stream_lines {
        assert_eq!(
            line.alignment,
            Some(Alignment::Center),
            "centered streaming lines should use center alignment"
        );
        assert_eq!(
            extract_line_text(line)
                .chars()
                .take_while(|c| *c == ' ')
                .count(),
            0,
            "streamed assistant lines should not be manually left padded"
        );
    }
}

#[test]
fn test_prepare_messages_centered_streaming_recenters_structured_markdown_like_final_render() {
    let content = "- stream-centering-alpha\n- stream-centering-beta";

    let streaming = TestState {
        centered_mode: true,
        status: ProcessingStatus::Streaming,
        streaming_text: content.to_string(),
        anim_elapsed: 10.0,
        ..Default::default()
    };
    let finalized = TestState {
        centered_mode: true,
        display_messages: vec![DisplayMessage::assistant(content)],
        ..Default::default()
    };

    let streaming_prepared = prepare::prepare_messages(&streaming, 120, 20);
    let finalized_prepared = prepare::prepare_messages(&finalized, 120, 20);

    let streaming_bullets: Vec<String> = streaming_prepared
        .materialize_all_lines()
        .iter()
        .map(extract_line_text)
        .filter(|line| {
            line.contains("stream-centering-alpha") || line.contains("stream-centering-beta")
        })
        .collect();
    let finalized_bullets: Vec<String> = finalized_prepared
        .materialize_all_lines()
        .iter()
        .map(extract_line_text)
        .filter(|line| {
            line.contains("stream-centering-alpha") || line.contains("stream-centering-beta")
        })
        .collect();

    assert_eq!(
        streaming_bullets.len(),
        2,
        "streaming={streaming_bullets:?}"
    );
    assert_eq!(
        streaming_bullets, finalized_bullets,
        "streaming structured markdown should match finalized centering"
    );
    assert!(
        streaming_bullets[0]
            .chars()
            .take_while(|ch| *ch == ' ')
            .count()
            > 40,
        "expected centered streaming list to keep left padding inside the centered block: {streaming_bullets:?}"
    );
}

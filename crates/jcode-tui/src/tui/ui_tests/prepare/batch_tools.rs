// Purpose: Exercise nested and flat batch arguments and the padding used for subcall lines.
// Invariants: Show grep patterns and paths from either argument shape and keep padding inside the rendered row.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_tests/prepare/batch_tools.rs
// ├── crates/jcode-config-types/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-tui-markdown/src/markdown_context.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/ui_messages_tool_rendering.rs
// ├── crates/jcode-tui/src/tui/ui_transitions.rs
// ├── external: ratatui [test]
// └── external: serde_json [test]
use super::*;

#[test]
fn test_render_tool_message_batch_nested_subcall_params_still_render() {
    let msg = DisplayMessage {
        role: "tool".to_string(),
        content: "--- [1] grep ---\nok\n\nCompleted: 1 succeeded, 0 failed".to_string(),
        tool_calls: vec![],
        duration_secs: None,
        title: None,
        tool_data: Some(ToolCall {
            id: "call_batch_2".to_string(),
            name: "batch".to_string(),
            input: serde_json::json!({
                "tool_calls": [
                    {"tool": "grep", "parameters": {"pattern": "TODO", "path": "src"}}
                ]
            }),
            intent: None,
            thought_signature: None,
        }),
    };

    let lines = render_tool_message(&msg, 120, crate::config::DiffDisplayMode::Off);
    let rendered: Vec<String> = lines.iter().map(extract_line_text).collect();

    assert_eq!(rendered.len(), 2, "rendered={rendered:?}");
    assert!(
        rendered[0].contains("✓ batch 1 call"),
        "rendered={rendered:?}"
    );
    assert!(
        rendered
            .iter()
            .any(|line| line.contains("✓ grep 'TODO' in src")),
        "missing grep subtool in {rendered:?}"
    );
}

#[test]
fn test_render_tool_message_batch_flat_grep_subcall_uses_pattern_and_path() {
    let msg = DisplayMessage {
        role: "tool".to_string(),
        content: "--- [1] grep ---\nok\n\nCompleted: 1 succeeded, 0 failed".to_string(),
        tool_calls: vec![],
        duration_secs: None,
        title: None,
        tool_data: Some(ToolCall {
            id: "call_batch_3".to_string(),
            name: "batch".to_string(),
            input: serde_json::json!({
                "tool_calls": [
                    {"tool": "grep", "pattern": "TODO", "path": "src"}
                ]
            }),
            intent: None,
            thought_signature: None,
        }),
    };

    let lines = render_tool_message(&msg, 120, crate::config::DiffDisplayMode::Off);
    let rendered: Vec<String> = lines.iter().map(extract_line_text).collect();

    assert_eq!(rendered.len(), 2, "rendered={rendered:?}");
    assert!(
        rendered[0].contains("✓ batch 1 call"),
        "rendered={rendered:?}"
    );
    assert!(
        rendered
            .iter()
            .any(|line| line.contains("✓ grep 'TODO' in src")),
        "missing grep subtool in {rendered:?}"
    );
}

#[test]
fn test_render_tool_message_batch_subcall_lines_alignment_unset() {
    let msg = DisplayMessage {
        role: "tool".to_string(),
        content: "--- [1] read ---\nok\n\n--- [2] grep ---\nok\n\nCompleted: 2 succeeded, 0 failed"
            .to_string(),
        tool_calls: vec![],
        duration_secs: None,
        title: None,
        tool_data: Some(ToolCall {
            id: "call_batch_align".to_string(),
            name: "batch".to_string(),
            input: serde_json::json!({
                "tool_calls": [
                    {"tool": "read", "file_path": "src/session.rs", "offset": 0, "limit": 420},
                    {"tool": "grep", "pattern": "TODO", "path": "src"}
                ]
            }),
            intent: None,
            thought_signature: None,
        }),
    };

    // In non-centered mode, lines have no alignment set
    crate::tui::markdown::set_center_code_blocks(false);
    let lines = render_tool_message(&msg, 120, crate::config::DiffDisplayMode::Off);
    for line in &lines {
        assert_eq!(
            line.alignment, None,
            "non-centered tool lines should have no alignment set"
        );
    }

    // In centered mode, lines are left-aligned with padding prepended
    crate::tui::markdown::set_center_code_blocks(true);
    let lines = render_tool_message(&msg, 120, crate::config::DiffDisplayMode::Off);
    for line in &lines {
        assert_eq!(
            line.alignment,
            Some(Alignment::Left),
            "centered tool lines should be left-aligned with padding"
        );
        assert!(
            line.spans[0].content.starts_with(' '),
            "first span should be padding spaces"
        );
    }
    crate::tui::markdown::set_center_code_blocks(false);
}

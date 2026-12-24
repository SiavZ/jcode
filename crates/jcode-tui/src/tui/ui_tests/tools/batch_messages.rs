// Purpose: Check that rendered batch messages list every subcall with its read details, token badge, timing and failure state.
// Invariants: Every subcall keeps its own row and never wraps on a narrow terminal.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_tests/tools/batch_messages.rs
// ├── crates/jcode-config-types/src/display_modes.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/ui_messages_tool_rendering.rs
// ├── crates/jcode-tui/src/tui/ui_transitions.rs
// └── external: serde_json [test]
use super::*;

#[test]
fn test_render_tool_message_batch_flat_subcall_params_include_read_details() {
    let msg = DisplayMessage {
        role: "tool".to_string(),
        content: "--- [1] read ---\nok\n\n--- [2] read ---\nok\n\nCompleted: 2 succeeded, 0 failed"
            .to_string(),
        tool_calls: vec![],
        duration_secs: None,
        title: None,
        tool_data: Some(ToolCall {
            id: "call_batch_1".to_string(),
            name: "batch".to_string(),
            input: serde_json::json!({
                "tool_calls": [
                    {"tool": "read", "file_path": "src/session.rs", "offset": 0, "limit": 420},
                    {"tool": "read", "file_path": "src/main.rs", "offset": 2320, "limit": 220}
                ]
            }),
            intent: None,
            thought_signature: None,
        }),
    };

    let lines = render_tool_message(&msg, 120, crate::config::DiffDisplayMode::Off);
    let rendered: Vec<String> = lines.iter().map(extract_line_text).collect();

    assert_eq!(rendered.len(), 3, "rendered={rendered:?}");
    assert!(
        rendered[0].contains("✓ batch 2 calls"),
        "rendered={rendered:?}"
    );
    assert!(
        rendered
            .iter()
            .any(|line| line.contains("✓ read src/session.rs:0-420")),
        "missing first read subtool in {rendered:?}"
    );
    assert!(
        rendered
            .iter()
            .any(|line| line.contains("✓ read src/main.rs:2320-2540")),
        "missing second read subtool in {rendered:?}"
    );
}

#[test]
fn test_render_tool_message_batch_subcalls_show_individual_token_badges() {
    let msg = DisplayMessage {
            role: "tool".to_string(),
            content:
                "--- [1] read ---\n1234\n\n--- [2] grep ---\n12345678\n\nCompleted: 2 succeeded, 0 failed"
                    .to_string(),
            tool_calls: vec![],
            duration_secs: None,
            title: None,
            tool_data: Some(ToolCall {
                id: "call_batch_tokens".to_string(),
                name: "batch".to_string(),
                input: serde_json::json!({
                    "tool_calls": [
                        {"tool": "read", "file_path": "src/session.rs", "offset": 0, "limit": 1},
                        {"tool": "grep", "pattern": "TODO", "path": "src"}
                    ]
                }),
                intent: None, thought_signature: None, }),
        };

    let lines = render_tool_message(&msg, 120, crate::config::DiffDisplayMode::Off);
    let rendered: Vec<String> = lines.iter().map(extract_line_text).collect();

    assert_eq!(rendered.len(), 3, "rendered={rendered:?}");
    assert!(
        rendered[0].contains("✓ batch 2 calls"),
        "rendered={rendered:?}"
    );
    assert!(
        rendered[1].contains("read src/session.rs:0-1") && rendered[1].contains("1 tok"),
        "rendered={rendered:?}"
    );
    assert!(
        rendered[2].contains("grep 'TODO' in src") && rendered[2].contains("2 tok"),
        "rendered={rendered:?}"
    );
}

#[test]
fn test_render_tool_message_batch_first_subcall_token_badge_with_timing_prefix() {
    let msg = DisplayMessage {
        role: "tool".to_string(),
        content: "[tool timing: start=2026-05-14T14:10:08.525Z finish=2026-05-14T14:10:08.598Z duration=73ms] --- [1] bash ---\n12345678\n\n--- [2] bash ---\n12345678\n\nCompleted: 2 succeeded, 0 failed"
            .to_string(),
        tool_calls: vec![],
        duration_secs: None,
        title: None,
        tool_data: Some(ToolCall {
            id: "call_batch_tokens_timing_prefix".to_string(),
            name: "batch".to_string(),
            input: serde_json::json!({
                "tool_calls": [
                    {"tool": "bash", "command": "echo first"},
                    {"tool": "bash", "command": "echo second"}
                ]
            }),
            intent: None, thought_signature: None, }),
    };

    let lines = render_tool_message(&msg, 120, crate::config::DiffDisplayMode::Off);
    let rendered: Vec<String> = lines.iter().map(extract_line_text).collect();

    assert_eq!(rendered.len(), 3, "rendered={rendered:?}");
    assert!(
        rendered[1].contains("bash $ echo first") && rendered[1].contains("2 tok"),
        "first subcall should keep its token badge despite timing prefix: {rendered:?}"
    );
    assert!(
        rendered[2].contains("bash $ echo second") && rendered[2].contains("2 tok"),
        "rendered={rendered:?}"
    );
}

#[test]
fn test_render_tool_message_batch_last_subcall_keeps_token_badge_without_trailing_newline() {
    let msg = DisplayMessage {
        role: "tool".to_string(),
        content: "--- [1] read ---\n1234\n\n--- [2] grep ---".to_string(),
        tool_calls: vec![],
        duration_secs: None,
        title: None,
        tool_data: Some(ToolCall {
            id: "call_batch_tokens_no_newline".to_string(),
            name: "batch".to_string(),
            input: serde_json::json!({
                "tool_calls": [
                    {"tool": "read", "file_path": "src/session.rs", "offset": 0, "limit": 1},
                    {"tool": "grep", "pattern": "TODO", "path": "src"}
                ]
            }),
            intent: None,
            thought_signature: None,
        }),
    };

    let lines = render_tool_message(&msg, 120, crate::config::DiffDisplayMode::Off);
    let rendered: Vec<String> = lines.iter().map(extract_line_text).collect();

    assert_eq!(rendered.len(), 3, "rendered={rendered:?}");
    assert!(
        rendered[1].contains("read src/session.rs:0-1") && rendered[1].contains("1 tok"),
        "rendered={rendered:?}"
    );
    assert!(
        rendered[2].contains("grep 'TODO' in src") && rendered[2].contains("0 tok"),
        "rendered={rendered:?}"
    );
}

#[test]
fn test_render_tool_message_batch_partial_failure_shows_all_subcalls() {
    let msg = DisplayMessage {
        role: "tool".to_string(),
        content: "--- [1] read ---
ok

--- [2] agentgrep ---
Error: missing field `mode`

--- [3] grep ---
ok

Completed: 2 succeeded, 1 failed"
            .to_string(),
        tool_calls: vec![],
        duration_secs: None,
        title: None,
        tool_data: Some(ToolCall {
            id: "call_batch_partial".to_string(),
            name: "batch".to_string(),
            input: serde_json::json!({
                "tool_calls": [
                    {"tool": "read", "file_path": "src/lib.rs"},
                    {"tool": "agentgrep"},
                    {"tool": "grep", "pattern": "TODO", "path": "src"}
                ]
            }),
            intent: Some("Inspect schemas".to_string()),
            thought_signature: None,
        }),
    };

    let lines = render_tool_message(&msg, 120, crate::config::DiffDisplayMode::Off);
    let rendered: Vec<String> = lines.iter().map(extract_line_text).collect();

    assert!(
        rendered[0].contains("⚠ batch · Inspect schemas · 2/3 succeeded"),
        "rendered={rendered:?}"
    );
    assert!(
        rendered.iter().any(|line| line.contains("✗ agentgrep")),
        "failed subcall should be attributed to agentgrep: {rendered:?}"
    );
    assert!(
        rendered
            .iter()
            .any(|line| line.contains("╰─missing field `mode`"))
    );
    assert!(
        rendered
            .iter()
            .any(|line| line.contains("✓ read src/lib.rs")),
        "successful read subcall should still be visible: {rendered:?}"
    );
    assert!(
        rendered
            .iter()
            .any(|line| line.contains("✓ grep 'TODO' in src")),
        "successful grep subcall should still be visible: {rendered:?}"
    );
}

#[test]
fn test_render_tool_message_batch_all_failed_marks_all_children_failed() {
    let msg = DisplayMessage {
        role: "tool".to_string(),
        content: "--- [1] agentgrep ---\nError: missing field `mode`\n\n--- [2] agentgrep ---\nError: missing field `mode`\n\n--- [3] agentgrep ---\nError: missing field `mode`\n\nCompleted: 0 succeeded, 3 failed"
            .to_string(),
        tool_calls: vec![],
        duration_secs: None,
        title: None,
        tool_data: Some(ToolCall {
            id: "call_batch_all_failed".to_string(),
            name: "batch".to_string(),
            input: serde_json::json!({
                "tool_calls": [
                    {"tool": "agentgrep"},
                    {"tool": "agentgrep"},
                    {"tool": "agentgrep"}
                ]
            }),
            intent: None, thought_signature: None, }),
    };

    let lines = render_tool_message(&msg, 120, crate::config::DiffDisplayMode::Off);
    let rendered: Vec<String> = lines.iter().map(extract_line_text).collect();

    assert!(
        rendered[0].contains("✗ batch 3/3 failed"),
        "rendered={rendered:?}"
    );
    let failed_children = rendered
        .iter()
        .filter(|line| line.contains("✗ agentgrep"))
        .count();
    assert_eq!(failed_children, 3, "rendered={rendered:?}");
    assert_eq!(
        rendered
            .iter()
            .filter(|line| line.contains("╰─missing field `mode`"))
            .count(),
        3
    );
    assert!(
        !rendered
            .iter()
            .any(|line| line.contains("✓ agentgrep") || line.contains("agentgrep missing mode")),
        "rendered={rendered:?}"
    );
}

#[test]
fn test_render_tool_message_batch_includes_start_end_read_details() {
    let msg = DisplayMessage {
        role: "tool".to_string(),
        content: "--- [1] read ---\nok\n\nCompleted: 1 succeeded, 0 failed".to_string(),
        tool_calls: vec![],
        duration_secs: None,
        title: None,
        tool_data: Some(ToolCall {
            id: "call_batch_range".to_string(),
            name: "batch".to_string(),
            input: serde_json::json!({
                "tool_calls": [
                    {"tool": "read", "file_path": "src/tool/read.rs", "start_line": 10, "end_line": 20}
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
            .any(|line| line.contains("✓ read src/tool/read.rs:10-20")),
        "missing read subtool in {rendered:?}"
    );
}

#[test]
fn test_render_tool_message_batch_rows_do_not_soft_wrap_on_narrow_width() {
    let msg = DisplayMessage {
        role: "tool".to_string(),
        content: "--- [1] read ---\nok\n\nCompleted: 1 succeeded, 0 failed".to_string(),
        tool_calls: vec![],
        duration_secs: None,
        title: None,
        tool_data: Some(ToolCall {
            id: "call_batch_narrow".to_string(),
            name: "batch".to_string(),
            input: serde_json::json!({
                "tool_calls": [
                    {
                        "tool": "read",
                        "file_path": "src/tui/really/long/nested/location/ui_messages.rs",
                        "offset": 120,
                        "limit": 40
                    }
                ]
            }),
            intent: None,
            thought_signature: None,
        }),
    };

    let lines = render_tool_message(&msg, 32, crate::config::DiffDisplayMode::Off);
    let rendered: Vec<String> = lines.iter().map(extract_line_text).collect();

    assert_eq!(rendered.len(), 2, "rendered={rendered:?}");
    assert!(
        rendered.iter().all(|line| line.width() <= 31),
        "rendered={rendered:?}"
    );
    assert!(rendered[1].contains('…'), "rendered={rendered:?}");
    assert!(rendered[1].contains("tok"), "rendered={rendered:?}");
}

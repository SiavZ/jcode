// Purpose: Check failure reasons of tools and batches.
// Invariants: Render through the same functions as the transcript and compare visible text.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_messages/tool_failure_row_tests.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui-style/src/color.rs
// ├── crates/jcode-tui-style/src/theme.rs
// ├── crates/jcode-tui/src/tui/ui_messages/tests.rs
// ├── crates/jcode-tui/src/tui/ui_messages_helpers_01.rs
// ├── crates/jcode-tui/src/tui/ui_messages_tool_rendering.rs
// └── crates/jcode-tui/src/tui/ui_tools.rs
use super::*;

#[test]
fn render_tool_message_failures_keep_normal_headers_and_muted_reasons() {
    for (name, input, description) in [
        (
            "read",
            serde_json::json!({"file_path": "src/文件.rs"}),
            "src/文件.rs",
        ),
        (
            "edit",
            serde_json::json!({"file_path": "src/文件.rs", "old_string": "old", "new_string": "new"}),
            "src/文件.rs",
        ),
        (
            "bash",
            serde_json::json!({"command": "cat 文件.rs"}),
            "cat 文件.rs",
        ),
    ] {
        for intent in [None, Some("Inspect 文件 e\u{301}")] {
            let msg = DisplayMessage {
                role: "tool".to_string(),
                content: "Error: permission denied 文件\nFull diagnostic retained".to_string(),
                tool_calls: Vec::new(),
                duration_secs: None,
                title: None,
                tool_data: Some(crate::message::ToolCall {
                    id: "failure_style".to_string(),
                    name: name.to_string(),
                    input: input.clone(),
                    intent: intent.map(str::to_string),
                    thought_signature: None,
                }),
            };
            let lines = render_tool_message(&msg, 140, crate::config::DiffDisplayMode::Inline);
            assert_eq!(lines.len(), 2, "{name}");
            let header = extract_line_text(&lines[0]);
            assert!(
                header.trim_start().starts_with(&format!("✗ {name}")),
                "{header}"
            );
            assert!(header.contains(intent.unwrap_or(description)), "{header}");
            assert!(!header.contains("permission denied"));
            assert!(lines[0].spans.iter().any(
                |span| span.content.contains("✗") && span.style.fg == Some(rgb(220, 100, 100))
            ));
            assert!(
                lines[0]
                    .spans
                    .iter()
                    .any(|span| span.content == name && span.style.fg == Some(tool_color()))
            );
            assert!(
                extract_line_text(&lines[1])
                    .trim_start()
                    .starts_with("╰─permission denied")
            );
            assert!(
                lines[1].spans.iter().all(
                    |span| span.content.trim().is_empty() || span.style.fg == Some(dim_color())
                )
            );
            assert!(msg.content.contains("Full diagnostic retained"));
            for width in [0, 1, 2, 5, 8, 16, 32] {
                for line in render_tool_message(&msg, width, crate::config::DiffDisplayMode::Inline)
                {
                    assert!(
                        UnicodeWidthStr::width(extract_line_text(&line).as_str()) <= width as usize
                    );
                }
            }
            let mut successful = msg.clone();
            successful.content = "ok".to_string();
            let success_lines =
                render_tool_message(&successful, 140, crate::config::DiffDisplayMode::Off);
            assert_eq!(
                header.find('✗'),
                extract_line_text(&success_lines[0]).find('✓')
            );
            assert_eq!(
                extract_line_text(&lines[1]).find('╰').unwrap(),
                header.find('✗').unwrap()
            );
            assert!(
                extract_line_text(&success_lines[0])
                    .trim_start()
                    .starts_with(&format!("✓ {name}"))
            );
            assert!(
                !success_lines
                    .iter()
                    .any(|line| extract_line_text(line).contains("╰"))
            );
        }
    }
}

#[test]
fn render_tool_message_mixed_batch_keeps_call_labels_and_nested_failure_reason() {
    let msg = DisplayMessage {
        role: "tool".to_string(),
        content: "--- [1] read ---\nError: permission denied 文件\nFull diagnostic\n\n--- [2] bash ---\nok\n\nCompleted: 1 succeeded, 1 failed".to_string(),
        tool_calls: Vec::new(), duration_secs: None, title: None,
        tool_data: Some(crate::message::ToolCall {
            id: "mixed".to_string(), name: "batch".to_string(),
            input: serde_json::json!({"tool_calls": [
                {"tool": "read", "parameters": {"file_path": "文件.rs"}, "intent": "Read 文件"},
                {"tool": "bash", "parameters": {"command": "true"}, "intent": "Check success"}
            ]}), intent: None, thought_signature: None,
        }),
    };
    let lines = render_tool_message(&msg, 140, crate::config::DiffDisplayMode::Off);
    assert_eq!(lines.len(), 4);
    assert_eq!(
        extract_line_text(&lines[2]).find('╰').unwrap(),
        extract_line_text(&lines[1]).find('✗').unwrap()
    );
    assert!(extract_line_text(&lines[0]).contains("⚠ batch"));
    assert!(
        extract_line_text(&lines[1])
            .trim_start()
            .starts_with("✗ read · Read 文件")
    );
    assert!(!extract_line_text(&lines[1]).contains("permission"));
    assert!(
        extract_line_text(&lines[2])
            .trim_start()
            .starts_with("╰─permission denied")
    );
    assert!(
        lines[2]
            .spans
            .iter()
            .all(|span| span.content.trim().is_empty() || span.style.fg == Some(dim_color()))
    );
    assert!(
        extract_line_text(&lines[3])
            .trim_start()
            .starts_with("✓ bash · Check success")
    );
    for width in [0, 1, 2, 8, 16, 32] {
        for line in render_tool_message(&msg, width, crate::config::DiffDisplayMode::Off) {
            assert!(UnicodeWidthStr::width(extract_line_text(&line).as_str()) <= width as usize);
        }
    }
}

#[test]
fn compact_batch_distinguishes_source_from_real_shell_errors() {
    let mut msg = DisplayMessage::tool(
        "--- [1] bash ---\nstruct Request {\n    error: Option<String>,\n}\n\n--- [2] bash ---\nok\n\nCompleted: 2 succeeded, 0 failed",
        crate::message::ToolCall {
            id: "example-batch".into(),
            name: "batch".into(),
            input: serde_json::json!({"tool_calls": [
                {"tool": "bash", "command": "cat example.rs", "intent": "Check fields"},
                {"tool": "bash", "parameters": {"command": "rg clue", "intent": "Find clue"}}
            ]}),
            intent: Some("Check source".into()),
            thought_signature: None,
        },
    );
    let render = |msg: &DisplayMessage| {
        render_tool_message(msg, 94, crate::config::DiffDisplayMode::Off)
            .iter()
            .map(extract_line_text)
            .collect::<Vec<_>>()
    };
    let rows = render(&msg);
    assert_eq!(rows.len(), 3, "{rows:?}");
    assert!(rows.iter().all(|s| s.trim_start().starts_with('✓')));
    // The footer counts successful tool invocations, not shell exit codes.
    msg.content = msg.content.replace("\nok\n", "\nExit code: 1\n");
    let rows = render(&msg);
    assert_eq!(rows.len(), 4, "{rows:?}");
    assert!(rows[1].contains("✓ bash"));
    assert!(rows[2].contains("✗ bash"));
    assert_eq!(rows[3].trim(), "╰─no matches · exit 1");
    msg.content = msg.content.replace(
        "Exit code: 1",
        "rg: missing.rs: No such file or directory\nExit code: 2",
    );
    assert_eq!(
        render(&msg)[3].trim(),
        "╰─rg: missing.rs: No such file or directory"
    );
}

#[test]
fn compact_shell_reason_keeps_the_cause_after_a_long_path() {
    let output = format!(
        "cat: {}file.rs: Permission denied\nExit code: 1",
        "文件/".repeat(28)
    );
    let msg = DisplayMessage::tool(
        output.clone(),
        crate::message::ToolCall {
            id: "long-path".into(),
            name: "bash".into(),
            input: serde_json::json!({"command":"cat file.rs"}),
            intent: Some("Read source".into()),
            thought_signature: None,
        },
    );
    let rows = render_tool_message(&msg, 60, crate::config::DiffDisplayMode::Off);
    assert_eq!(rows.len(), 2);
    let detail = extract_line_text(&rows[1]);
    assert!(
        detail.contains('…') && detail.ends_with("Permission denied"),
        "{detail}"
    );
    assert!(rows[1].width() < 60);
    assert_eq!(msg.content, output);
}

#[test]
fn render_tool_message_batch_level_failure_does_not_invent_successful_children() {
    let msg = DisplayMessage {
        role: "tool".to_string(),
        content: "Error: invalid tool_calls payload".to_string(),
        tool_calls: Vec::new(),
        duration_secs: None,
        title: None,
        tool_data: Some(crate::message::ToolCall {
            id: "invalid_batch".to_string(),
            name: "batch".to_string(),
            input: serde_json::json!({"tool_calls": [{"tool": "read"}]}),
            intent: Some("Inspect sources".to_string()),
            thought_signature: None,
        }),
    };
    let lines = render_tool_message(&msg, 120, crate::config::DiffDisplayMode::Off);
    assert_eq!(lines.len(), 2);
    assert!(extract_line_text(&lines[0]).contains("✗ batch · Inspect sources"));
    assert!(extract_line_text(&lines[1]).contains("╰─invalid tool_calls payload"));
}

#[test]
fn compact_error_rows_normalize_logged_wrappers_and_align_under_status() {
    let raw = "Error: [selfdev] Error: `selfdev build` requires a non-empty `reason` so other queued agents can see why the build is needed.";
    let mut msg = DisplayMessage::system(raw);
    msg.role = "tool".to_string();
    msg.tool_data = Some(crate::message::ToolCall {
        id: "logged-selfdev".to_string(),
        name: "selfdev".to_string(),
        input: serde_json::json!({"action": "build"}),
        intent: Some("Build UI".to_string()),
        thought_signature: None,
    });
    let lines = render_tool_message(&msg, 180, crate::config::DiffDisplayMode::Off);
    assert_eq!(lines.len(), 2);
    let reason = extract_line_text(&lines[1]);
    assert!(
        reason.contains("`selfdev build` requires a non-empty `reason`"),
        "{reason}"
    );
    assert!(
        !reason.contains("Error:") && !reason.contains("error:") && !reason.contains("[selfdev]"),
        "{reason}"
    );
    let wide_reason = extract_line_text(&compact_failure_line(
        &tools_ui::tool_failure_reason(None, raw).unwrap(),
        180,
        2,
    ));
    assert!(
        !wide_reason.contains('…'),
        "wide reasons must not be pre-truncated: {wide_reason}"
    );
    assert_eq!(extract_line_text(&lines[0]).find('✗'), reason.find('╰'));
    assert_eq!(msg.content, raw, "normalization must not change raw logs");
}

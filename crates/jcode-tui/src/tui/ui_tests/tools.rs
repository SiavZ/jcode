// Purpose: Check patch summaries and headers, tool activity detail, token badges and single tool rows, and load the batch and summary test modules.
// Invariants: Tool rows stay on one line and keep their token badge; tests that show technical detail turn the override off again.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_tests/tools.rs
// ├── crates/jcode-config-types/src/display_modes.rs
// ├── crates/jcode-core/src/util.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui-render/src/lib.rs
// ├── crates/jcode-tui/src/tui/ui/test_render_lock.rs
// ├── crates/jcode-tui/src/tui/ui_frame_rendering.rs
// ├── crates/jcode-tui/src/tui/ui_messages_tool_rendering.rs
// ├── crates/jcode-tui/src/tui/ui_tests/mod.rs
// ├── crates/jcode-tui/src/tui/ui_tests/tool_activity_tests.rs
// ├── crates/jcode-tui/src/tui/ui_tests/tools/batch_messages.rs
// ├── crates/jcode-tui/src/tui/ui_tests/tools/batch_subcalls.rs
// ├── crates/jcode-tui/src/tui/ui_tests/tools/summary_actions.rs
// ├── crates/jcode-tui/src/tui/ui_tests/tools/summary_truncation.rs
// ├── crates/jcode-tui/src/tui/ui_tools.rs
// ├── crates/jcode-tui/src/tui/ui_tools/patch_summary.rs
// ├── crates/jcode-tui/src/tui/ui_tools/previews.rs
// ├── crates/jcode-tui/src/tui/ui_transitions.rs
// ├── external: ratatui [test]
// └── external: serde_json [test]
use super::*;

#[test]
fn test_summarize_apply_patch_input_ignores_begin_marker() {
    let patch = "*** Begin Patch\n*** Update File: src/lib.rs\n@@\n-old\n+new\n*** End Patch\n";
    let summary = tools_ui::summarize_apply_patch_input(patch);
    assert_eq!(summary, "src/lib.rs (6 lines)");
}

#[test]
fn test_summarize_apply_patch_input_multiple_files() {
    let patch = "*** Begin Patch\n*** Update File: a.txt\n@@\n-a\n+b\n*** Update File: b.txt\n@@\n-c\n+d\n*** End Patch\n";
    let summary = tools_ui::summarize_apply_patch_input(patch);
    assert_eq!(summary, "2 files (10 lines)");
}

#[test]
fn test_extract_apply_patch_primary_file() {
    let patch = "*** Begin Patch\n*** Add File: new/file.rs\n+fn main() {}\n*** End Patch\n";
    let file = tools_ui::extract_apply_patch_primary_file(patch);
    assert_eq!(file.as_deref(), Some("new/file.rs"));
}

#[test]
fn test_patch_summaries_preserve_line_counts() {
    let single = "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-old\n+new\n";
    assert_eq!(
        tools_ui::summarize_unified_patch_input(single),
        "src/lib.rs (5 lines)"
    );
    let multiple = format!("{single}--- /dev/null\n+++ b/new.rs\n@@ -0,0 +1 @@\n+new\n");
    assert_eq!(
        tools_ui::summarize_unified_patch_input(&multiple),
        "2 files (9 lines)"
    );
    for patch in ["", "@@\n-old\n+new\n"] {
        let expected = format!("({} lines)", patch.lines().count());
        assert_eq!(tools_ui::summarize_unified_patch_input(patch), expected);
        assert_eq!(tools_ui::summarize_apply_patch_input(patch), expected);
    }
}

#[test]
fn test_patch_headers_preserve_line_counts_and_token_severity() {
    let _guard = viewport_snapshot_test_lock();
    for (name, patch) in [
        (
            "patch",
            "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-old\n+new\n",
        ),
        (
            "apply_patch",
            "*** Begin Patch\n*** Update File: src/lib.rs\n@@\n-old\n+new\n*** End Patch\n",
        ),
    ] {
        let tool = crate::message::ToolCall {
            id: "call_patch_badge".to_string(),
            name: name.to_string(),
            input: serde_json::json!({"patch_text": patch}),
            intent: None,
            thought_signature: None,
        };
        for (tokens, color) in [
            (0, rgb(118, 118, 118)),
            (3_999, rgb(118, 118, 118)),
            (4_000, rgb(214, 184, 92)),
            (11_999, rgb(214, 184, 92)),
            (12_000, rgb(224, 118, 118)),
        ] {
            let output = "x".repeat(tokens * crate::util::APPROX_CHARS_PER_TOKEN);
            let msg = DisplayMessage {
                role: "tool".to_string(),
                content: output.clone(),
                tool_calls: Vec::new(),
                duration_secs: None,
                title: None,
                tool_data: Some(tool.clone()),
            };
            let standalone =
                messages::render_tool_message(&msg, 120, crate::config::DiffDisplayMode::Off);
            let batch = tools_ui::render_batch_subcall_line(
                &tool,
                "✓",
                color,
                50,
                Some(120),
                Some(&output),
            );
            let label = crate::util::format_approx_token_count(tokens);
            for line in [&standalone[0], &batch] {
                let text = line_plain_text(line);
                assert!(
                    text.contains(&format!("({} lines)", patch.lines().count())),
                    "{name}: {text}"
                );
                assert!(text.ends_with(&label), "{name}: {text}");
                let badge = line
                    .spans
                    .iter()
                    .find(|span| span.content == label)
                    .expect("missing token badge");
                assert_eq!(badge.style.fg, Some(color), "{name}: {tokens}");
            }
        }
    }
}

#[test]
fn test_token_badges_survive_full_terminal_draw() {
    let _guard = viewport_snapshot_test_lock();
    let patch = "*** Begin Patch\n*** Update File: src/lib.rs\n@@\n-old\n+new\n*** End Patch\n";
    let mut version = 100;
    for centered_mode in [false, true] {
        for width in [60, 120] {
            for (tokens, color) in [
                (1_900, rgb(118, 118, 118)),
                (4_000, rgb(214, 184, 92)),
                (12_000, rgb(224, 118, 118)),
            ] {
                for batch in [false, true] {
                    let output = "x".repeat(tokens * crate::util::APPROX_CHARS_PER_TOKEN);
                    let (name, input, content) = if batch {
                        (
                            "batch",
                            serde_json::json!({"tool_calls": [{
                                "tool": "apply_patch", "patch_text": patch
                            }]}),
                            format!(
                                "--- [1] apply_patch ---\n{output}\n\nCompleted: 1 succeeded, 0 failed"
                            ),
                        )
                    } else {
                        (
                            "apply_patch",
                            serde_json::json!({"patch_text": patch}),
                            output,
                        )
                    };
                    version += 1;
                    let state = TestState {
                        display_messages: vec![DisplayMessage {
                            role: "tool".to_string(),
                            content,
                            tool_calls: Vec::new(),
                            duration_secs: None,
                            title: None,
                            tool_data: Some(crate::message::ToolCall {
                                id: format!("badge_{version}"),
                                name: name.to_string(),
                                input,
                                intent: None,
                                thought_signature: None,
                            }),
                        }],
                        messages_version: version,
                        centered_mode,
                        suppress_info_widgets: true,
                        ..Default::default()
                    };
                    clear_test_render_state_for_tests();
                    let backend = ratatui::backend::TestBackend::new(width, 24);
                    let mut terminal = ratatui::Terminal::new(backend).expect("terminal");
                    terminal.draw(|frame| draw(frame, &state)).expect("draw");
                    let buffer = terminal.backend().buffer();
                    let label = crate::util::format_approx_token_count(tokens);
                    let rows: Vec<String> = (0..24)
                        .map(|y| (0..width).map(|x| buffer[(x, y)].symbol()).collect())
                        .collect();
                    let y = rows
                        .iter()
                        .position(|row| row.contains("apply_patch"))
                        .unwrap_or_else(|| panic!("missing tool row: {rows:#?}"))
                        as u16;
                    let row = &rows[y as usize];
                    // A standalone patch's summary lives on the inline diff
                    // header, so only batch subcall rows still carry it.
                    assert_eq!(row.contains("(6 lines)"), batch, "{row}");
                    assert!(row.trim_end().ends_with(&label), "{row}");
                    let x = (0..width)
                        .find(|&x| {
                            (x..width)
                                .map(|x| buffer[(x, y)].symbol())
                                .collect::<String>()
                                .starts_with(&label)
                        })
                        .expect("visible token label");
                    for column in x..x + label.len() as u16 {
                        assert_eq!(buffer[(column, y)].fg, color, "{row}");
                    }
                    println!(
                        "width={width} centered={centered_mode} batch={batch} fg={color:?}: {}",
                        row.trim()
                    );
                }
            }
        }
    }
}

#[test]
fn test_tool_activity_detail_prefixes_intent_for_gmail_and_browser() {
    tools_ui::tests_tool_call_details_override::set(true);
    let gmail = ToolCall {
        id: "call_gmail_intent".to_string(),
        name: "gmail".to_string(),
        input: serde_json::json!({
            "action": "search",
            "query": "is:unread",
            "intent": "Check unread mail"
        }),
        intent: Some("Check unread mail".to_string()),
        thought_signature: None,
    };
    let detail = tools_ui::get_tool_activity_detail(&gmail);
    assert!(detail.starts_with("Check unread mail"), "detail={detail:?}");
    assert!(detail.contains("is:unread"), "detail={detail:?}");

    let browser = ToolCall {
        id: "call_browser_intent".to_string(),
        name: "browser".to_string(),
        input: serde_json::json!({
            "action": "open",
            "url": "https://example.com",
            "intent": "Open docs page"
        }),
        intent: Some("Open docs page".to_string()),
        thought_signature: None,
    };
    let detail = tools_ui::get_tool_activity_detail(&browser);
    assert!(detail.starts_with("Open docs page"), "detail={detail:?}");
    assert!(detail.contains("example.com"), "detail={detail:?}");
    tools_ui::tests_tool_call_details_override::set(false);
}

/// By default (tool_call_details off) the activity detail is the intent alone.
#[test]
fn test_tool_activity_detail_hides_technical_summary_by_default() {
    let gmail = ToolCall {
        id: "call_gmail_intent_only".to_string(),
        name: "gmail".to_string(),
        input: serde_json::json!({
            "action": "search",
            "query": "is:unread",
            "intent": "Check unread mail"
        }),
        intent: Some("Check unread mail".to_string()),
        thought_signature: None,
    };
    let detail = tools_ui::get_tool_activity_detail(&gmail);
    assert_eq!(detail, "Check unread mail");
}

#[test]
fn test_render_tool_message_keeps_token_badge_when_intent_is_truncated() {
    let msg = DisplayMessage {
        role: "tool".to_string(),
        content: "ok".to_string(),
        tool_calls: vec![],
        duration_secs: None,
        title: None,
        tool_data: Some(ToolCall {
            id: "call_long_intent".to_string(),
            name: "bash".to_string(),
            input: serde_json::json!({
                "command": "cargo test --package jcode --lib tui::ui::tests::very_long_test_name -- --nocapture"
            }),
            intent: Some(
                "Inspect and validate the extremely long wrapping behavior for tool rows"
                    .to_string(),
            ),
            thought_signature: None,
        }),
    };

    let lines = render_tool_message(&msg, 48, crate::config::DiffDisplayMode::Off);
    let rendered: Vec<String> = lines.iter().map(extract_line_text).collect();

    assert!(!rendered.is_empty(), "rendered={rendered:?}");
    assert!(rendered[0].width() <= 47, "rendered={rendered:?}");
    assert!(rendered[0].contains('…'), "rendered={rendered:?}");
    assert!(rendered[0].contains("tok"), "rendered={rendered:?}");
}

/// With an intent present, the bash command preview must never spill onto a
/// second `$ ...` line. It renders inline when it fits and is dropped when it
/// does not.
#[test]
fn test_render_tool_message_with_intent_never_adds_second_command_line() {
    let msg = DisplayMessage {
        role: "tool".to_string(),
        content: "ok".to_string(),
        tool_calls: vec![],
        duration_secs: None,
        title: None,
        tool_data: Some(ToolCall {
            id: "call_intent_no_wrap".to_string(),
            name: "bash".to_string(),
            input: serde_json::json!({
                "command": "set -euo pipefail; python -c 'import modal' && echo ready"
            }),
            intent: Some("Launch exactly one paid Opus canary".to_string()),
            thought_signature: None,
        }),
    };

    let lines = render_tool_message(&msg, 60, crate::config::DiffDisplayMode::Off);
    let rendered: Vec<String> = lines.iter().map(extract_line_text).collect();

    assert!(!rendered.is_empty(), "rendered={rendered:?}");
    assert_eq!(
        rendered.len(),
        1,
        "Bash output is hidden by default: {rendered:?}"
    );
    assert!(
        rendered
            .iter()
            .all(|line| !line.trim_start().starts_with('$')),
        "rendered={rendered:?}"
    );
}

#[test]
fn test_render_tool_message_keeps_bash_command_visible_when_row_is_narrow() {
    let msg = DisplayMessage {
        role: "tool".to_string(),
        content: "2\n".to_string(),
        tool_calls: vec![],
        duration_secs: None,
        title: None,
        tool_data: Some(ToolCall {
            id: "call_narrow_bash".to_string(),
            name: "bash".to_string(),
            input: serde_json::json!({
                "command": "grep -rn \"unwrap()\" src/ --include=\"*.rs\" | wc -l"
            }),
            intent: None,
            thought_signature: None,
        }),
    };

    let lines = render_tool_message(&msg, 18, crate::config::DiffDisplayMode::Off);
    let rendered: Vec<String> = lines.iter().map(extract_line_text).collect();

    assert!(
        rendered.iter().any(|line| line.contains("bash")),
        "rendered={rendered:?}"
    );
    assert!(
        rendered.iter().any(|line| line.contains('$')),
        "narrow bash tool rows should include a command preview: {rendered:?}"
    );
}

/// The live activity line should surface the model-provided `intent` for any
/// tool (including swarm) ahead of the technical summary when tool call
/// details are enabled.
#[path = "tool_activity_tests.rs"]
mod activity;

#[path = "tools/batch_messages.rs"]
mod batch_messages;
#[path = "tools/batch_subcalls.rs"]
mod batch_subcalls;
#[path = "tools/summary_actions.rs"]
mod summary_actions;
#[path = "tools/summary_truncation.rs"]
mod summary_truncation;

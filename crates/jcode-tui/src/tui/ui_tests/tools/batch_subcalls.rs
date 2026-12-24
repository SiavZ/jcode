// Purpose: Check batch subcall parameters, intent and output parsing, and the line rendered for one subcall.
// Invariants: Flat and nested parameter shapes give the same result, and technical detail stays hidden by default.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_tests/tools/batch_subcalls.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-tui/src/tui/ui_tools.rs
// ├── crates/jcode-tui/src/tui/ui_tools/batch.rs
// ├── crates/jcode-tui/src/tui/ui_tools/previews.rs
// ├── crates/jcode-tui/src/tui/ui_transitions.rs
// └── external: serde_json [test]
use super::*;

#[test]
fn test_batch_subcall_params_supports_flat_and_nested_shapes() {
    let flat = serde_json::json!({
        "tool": "read",
        "file_path": "src/session.rs",
        "offset": 0,
        "limit": 420
    });
    let nested = serde_json::json!({
        "tool": "read",
        "parameters": {
            "file_path": "src/main.rs",
            "offset": 2320,
            "limit": 220
        }
    });

    let flat_params = tools_ui::batch_subcall_params(&flat);
    let nested_params = tools_ui::batch_subcall_params(&nested);

    assert_eq!(flat_params["file_path"], "src/session.rs");
    assert_eq!(flat_params["offset"], 0);
    assert_eq!(flat_params["limit"], 420);

    assert_eq!(nested_params["file_path"], "src/main.rs");
    assert_eq!(nested_params["offset"], 2320);
    assert_eq!(nested_params["limit"], 220);
}

#[test]
fn test_batch_subcall_params_excludes_name_key() {
    let with_name = serde_json::json!({
        "name": "read",
        "file_path": "src/lib.rs",
        "offset": 0,
        "limit": 100
    });
    let params = tools_ui::batch_subcall_params(&with_name);
    assert_eq!(params["file_path"], "src/lib.rs");
    assert_eq!(params["offset"], 0);
    assert!(params.get("name").is_none());
    assert!(params.get("tool").is_none());
}

#[test]
fn test_batch_subcall_intent_supports_flat_and_nested_shapes() {
    let flat = serde_json::json!({
        "tool": "read",
        "intent": "Inspect flat input",
        "file_path": "src/lib.rs"
    });
    let nested = serde_json::json!({
        "tool": "read",
        "parameters": {
            "intent": "Inspect nested input",
            "file_path": "src/main.rs"
        }
    });

    let flat_params = tools_ui::batch_subcall_params(&flat);
    let nested_params = tools_ui::batch_subcall_params(&nested);

    assert_eq!(
        tools_ui::batch_subcall_intent(&flat, &flat_params).as_deref(),
        Some("Inspect flat input")
    );
    assert_eq!(
        tools_ui::batch_subcall_intent(&nested, &nested_params).as_deref(),
        Some("Inspect nested input")
    );
}

#[test]
fn test_parse_batch_sub_outputs_strips_footer_and_tracks_errors() {
    let content = "--- [1] read ---\n1234\n\n--- [2] grep ---\nError: 12345678\n\nCompleted: 1 succeeded, 1 failed";

    let results = tools_ui::parse_batch_sub_outputs(content);

    assert_eq!(results.len(), 2);
    assert_eq!(results[0], "1234");
    assert!(tools_ui::tool_failure_reason(None, results[0]).is_none());
    assert_eq!(results[1], "Error: 12345678");
    assert_eq!(
        tools_ui::tool_failure_reason(None, results[1]).as_deref(),
        Some("12345678")
    );
}

#[test]
fn test_parse_batch_sub_outputs_keeps_final_header_without_trailing_newline() {
    let content = "--- [1] read ---\n1234\n\n--- [2] grep ---";

    let results = tools_ui::parse_batch_sub_outputs(content);

    assert_eq!(results.len(), 2, "results={results:?}");
    assert_eq!(results[0], "1234");
    assert_eq!(results[1], "");
    assert!(tools_ui::tool_failure_reason(None, results[1]).is_none());
}

#[test]
fn test_render_batch_subcall_line_keeps_full_bash_summary_when_row_fits() {
    let tool = ToolCall {
        id: "batch-1-bash".to_string(),
        name: "bash".to_string(),
        input: serde_json::json!({
            "command": "cargo test --package jcode --lib tui::ui::tests::render_tool_message_batch_rows_do_not_soft_wrap_on_narrow_width -- --nocapture"
        }),
        intent: None,
        thought_signature: None,
    };

    let line =
        tools_ui::render_batch_subcall_line(&tool, "✓", rgb(100, 180, 100), 32, Some(160), None);
    let rendered = extract_line_text(&line);

    assert!(
        rendered.contains("bash $ cargo test --package jcode"),
        "rendered={rendered:?}"
    );
    assert!(rendered.contains("-- --nocapture"), "rendered={rendered:?}");
    assert!(!rendered.contains('…'), "rendered={rendered:?}");
}

#[test]
fn test_render_batch_subcall_line_shows_model_provided_intent() {
    tools_ui::tests_tool_call_details_override::set(true);
    let tool = ToolCall {
        id: "batch-1-read".to_string(),
        name: "read".to_string(),
        input: serde_json::json!({"file_path": "src/tui/ui_messages.rs"}),
        intent: Some("Inspect completed batch rendering".to_string()),
        thought_signature: None,
    };

    let line =
        tools_ui::render_batch_subcall_line(&tool, "✓", rgb(100, 180, 100), 50, Some(120), None);
    let rendered = extract_line_text(&line);

    assert!(
        rendered.contains("read · Inspect completed batch rendering ·"),
        "rendered={rendered:?}"
    );
    assert!(rendered.contains("ui_messages.rs"), "rendered={rendered:?}");
    tools_ui::tests_tool_call_details_override::set(false);
}

/// By default (tool_call_details off) a subcall row with an intent shows only
/// the intent, not the dimmed technical summary.
#[test]
fn test_render_batch_subcall_line_hides_technical_detail_by_default() {
    let tool = ToolCall {
        id: "batch-1-read".to_string(),
        name: "read".to_string(),
        input: serde_json::json!({"file_path": "src/tui/ui_messages.rs"}),
        intent: Some("Inspect completed batch rendering".to_string()),
        thought_signature: None,
    };

    let line =
        tools_ui::render_batch_subcall_line(&tool, "✓", rgb(100, 180, 100), 50, Some(120), None);
    let rendered = extract_line_text(&line);

    assert!(
        rendered.contains("read · Inspect completed batch rendering"),
        "rendered={rendered:?}"
    );
    assert!(
        !rendered.contains("ui_messages.rs"),
        "technical detail should be hidden by default: {rendered:?}"
    );
}

#[test]
fn test_render_batch_subcall_line_shows_first_subcall_token_badge() {
    let tool = ToolCall {
        id: "agentgrep-default-mode".to_string(),
        name: "agentgrep".to_string(),
        input: serde_json::json!({
            "query": "pending_soft_interrupt",
            "path": "src/tui"
        }),
        intent: None,
        thought_signature: None,
    };

    let line = tools_ui::render_batch_subcall_line(
        &tool,
        "✓",
        rgb(100, 180, 100),
        50,
        Some(120),
        Some("query: pending_soft_interrupt\nmatches: 1 in 1 files\n"),
    );
    let rendered = extract_line_text(&line);

    assert!(
        rendered.contains("agentgrep grep 'pending_soft_interrupt'"),
        "rendered={rendered:?}"
    );
    assert!(rendered.contains("tok"), "rendered={rendered:?}");
}

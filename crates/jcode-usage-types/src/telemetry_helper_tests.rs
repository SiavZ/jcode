// Purpose: Check tool categories, workflow flags, labels and project profiles.
// Invariants: Labels lose ANSI and control characters before they are reported.
// Outbound module/file tree:
// crates/jcode-usage-types/src/telemetry_helper_tests.rs
// ├── crates/jcode-usage-types/src/lib.rs
// ├── crates/jcode-usage-types/src/telemetry.rs
// └── external: serde_json [test]
use super::*;

#[test]
fn classifies_known_tool_categories() {
    assert_eq!(
        classify_telemetry_tool_category("agentgrep"),
        TelemetryToolCategory::ReadSearch
    );
    assert_eq!(
        classify_telemetry_tool_category("apply_patch"),
        TelemetryToolCategory::Write
    );
    assert_eq!(
        classify_telemetry_tool_category("todo"),
        TelemetryToolCategory::Todo
    );
    assert_eq!(
        classify_telemetry_tool_category("todowrite"),
        TelemetryToolCategory::Todo
    );
    assert_eq!(
        classify_telemetry_tool_category("mcp__github__issue"),
        TelemetryToolCategory::Mcp
    );
}

#[test]
fn derives_workflow_flags_from_counts() {
    let chat = telemetry_workflow_flags_from_counts(TelemetryWorkflowCounts {
        had_user_prompt: true,
        ..TelemetryWorkflowCounts::default()
    });
    assert!(chat.chat_only);

    let coding = telemetry_workflow_flags_from_counts(TelemetryWorkflowCounts {
        had_user_prompt: true,
        tool_cat_write: 1,
        tests_run: 1,
        ..TelemetryWorkflowCounts::default()
    });
    assert!(!coding.chat_only);
    assert!(coding.coding_used);
    assert!(coding.tests_used);
}

#[test]
fn session_end_reason_labels_are_stable() {
    assert_eq!(SessionEndReason::NormalExit.as_str(), "normal_exit");
    assert_eq!(SessionEndReason::Disconnect.as_str(), "disconnect");
}

#[test]
fn sanitizes_ansi_and_control_characters() {
    assert_eq!(
        sanitize_telemetry_label("\u{1b}[1mclaude-opus-4-6\u{1b}[0m\n"),
        "claude-opus-4-6"
    );
}

#[test]
fn project_profile_tracks_languages_and_mixed_state() {
    let mut profile = TelemetryProjectProfile::default();
    profile.note_extension("rs");
    assert!(!profile.mixed());
    profile.note_extension("ts");
    assert!(profile.mixed());
    profile.note_extension("lock");
    assert!(profile.lang_rust);
    assert!(profile.lang_js_ts);
}

#[test]
fn sanitizes_feedback_text() {
    let raw = format!("  ok\u{0000}\n{}  ", "x".repeat(2100));
    let sanitized = sanitize_feedback_text(&raw);
    assert!(sanitized.starts_with("ok\n"));
    assert_eq!(sanitized.chars().count(), 2000);
    assert!(!sanitized.contains('\u{0000}'));
}

#[test]
fn detects_test_runs_from_tool_input() {
    assert!(looks_like_telemetry_test_run(
        "bash",
        &serde_json::json!({ "command": "cargo test -p jcode" })
    ));
    assert!(looks_like_telemetry_test_run(
        "schedule",
        &serde_json::json!({ "task": "run pytest overnight" })
    ));
    assert!(!looks_like_telemetry_test_run(
        "bash",
        &serde_json::json!({ "command": "cargo build" })
    ));
}

#[test]
fn extracts_mcp_server_names() {
    assert_eq!(
        mcp_telemetry_server_name("mcp__github__issue", &serde_json::Value::Null).as_deref(),
        Some("github")
    );
    assert_eq!(
        mcp_telemetry_server_name(
            "mcp",
            &serde_json::json!({ "server": "\u{1b}[1mlinear\u{1b}[0m" })
        )
        .as_deref(),
        Some("linear")
    );
}

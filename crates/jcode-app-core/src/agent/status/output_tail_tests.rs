// Purpose: Test which assistant text the automatic completion tail includes.
// Invariants: Tool activity, private reasoning and earlier responses never appear in the tail.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/status/output_tail_tests.rs
// ├── crates/jcode-app-core/src/agent/status.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-swarm-core/src/lib.rs
// └── external: serde_json [test]
use super::*;

fn message(role: &str, content: serde_json::Value) -> StoredMessage {
    serde_json::from_value(serde_json::json!({
        "id": "message", "role": role, "content": content,
    }))
    .unwrap()
}

#[test]
fn automatic_output_tail_excludes_tools_and_private_content() {
    let messages = vec![
        message(
            "assistant",
            serde_json::json!([{"type":"text", "text":"previous turn"}]),
        ),
        message(
            "user",
            serde_json::json!([{"type":"text", "text":"private user input"}]),
        ),
        message(
            "assistant",
            serde_json::json!([
                {"type":"reasoning", "text":"private reasoning must not leak"},
                {"type":"reasoning_trace", "text":"private trace must not leak"},
                {"type":"text", "text":"Implemented the parser fix."},
                {"type":"tool_result", "tool_use_id":"prior", "content":"private result must not leak"},
                {"type":"tool_use", "id":"test", "name":"bash", "input":{"intent":"Run parser tests"}}
            ]),
        ),
        message(
            "user",
            serde_json::json!([{"type":"text", "text":"tool stdout must not leak"}]),
        ),
        message("assistant", serde_json::json!([])),
    ];
    assert_eq!(
        assistant_output_tail_after(&messages, 1).as_deref(),
        Some("Implemented the parser fix.")
    );
    assert_eq!(assistant_output_tail_after(&messages, messages.len()), None);
    assert_eq!(assistant_output_tail_after(&messages, usize::MAX), None);
}

#[test]
fn automatic_output_tail_uses_only_latest_nonempty_assistant_response() {
    let messages = vec![
        message(
            "assistant",
            serde_json::json!([{"type":"text", "text":"first commentary"}]),
        ),
        message(
            "assistant",
            serde_json::json!([
                {"type":"text", "text":"final commentary"},
                {"type":"text", "text":"second paragraph"}
            ]),
        ),
        message(
            "assistant",
            serde_json::json!([
                {"type":"text", "text":" \n\t"},
                {"type":"tool_use", "id":"test", "name":"bash", "input":{}}
            ]),
        ),
    ];
    assert_eq!(
        assistant_output_tail_after(&messages, 0).as_deref(),
        Some("final commentary\n\nsecond paragraph")
    );
    assert_eq!(assistant_output_tail_after(&messages, 2), None);
}

#[test]
fn automatic_output_tail_preserves_utf8_when_truncating_latest_response() {
    let long = format!("{}\nLATEST RESULT", "界🦀".repeat(3000));
    let messages = [message(
        "assistant",
        serde_json::json!([{"type":"text", "text":long}]),
    )];
    let tail = assistant_output_tail_after(&messages, 0).unwrap();
    assert_eq!(
        tail.chars().count(),
        jcode_swarm_core::MAX_SWARM_COMPLETION_REPORT_CHARS
    );
    assert!(tail.starts_with("[Earlier response text truncated by jcode.]"));
    assert!(tail.ends_with("LATEST RESULT"));
}

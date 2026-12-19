// Purpose: Check the schema excerpt and correction text built for malformed tool calls.
// Invariants: Excerpts lead with required fields and compact types, and corrections include the expected schema or an unknown-tool note.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/response_recovery/malformed_tool_call_recovery_tests/schema_tests.rs
// ├── crates/jcode-app-core/src/agent/response_recovery/malformed_tool_call_recovery_tests.rs
// └── external: serde_json [test]
use super::*;
#[test]
fn schema_excerpt_leads_with_required_and_compact_types() {
    let write_like = json!({
        "type": "object",
        "properties": {
            "file_path": {"type": "string", "description": "o".repeat(1000)},
            "content": {"type": "string", "description": "o".repeat(1000)}
        },
        "required": ["file_path", "content"]
    });
    let excerpt = malformed_tool_schema_excerpt(&write_like);
    assert!(
        excerpt.starts_with("required: file_path, content"),
        "required must lead the excerpt, got: {excerpt}"
    );
    assert!(excerpt.contains("file_path:string"));
    assert!(excerpt.contains("content:string"));
    assert!(
        !excerpt.contains("oooo"),
        "long descriptions must be dropped for compactness, got: {excerpt}"
    );

    // A schema with far more properties than the budget still lists the
    // first fields and marks the overflow instead of hiding everything.
    let mut properties = serde_json::Map::new();
    for index in 0..60u32 {
        properties.insert(format!("field_{index:02}"), json!({"type": "string"}));
    }
    let many_properties = json!({"type": "object", "properties": properties});
    let excerpt = malformed_tool_schema_excerpt(&many_properties);
    assert!(excerpt.starts_with("properties: "), "got: {excerpt}");
    assert!(excerpt.contains("field_00"), "got: {excerpt}");
    assert!(
        excerpt.contains("...("),
        "overflow marker expected: {excerpt}"
    );

    let bare = json!({"type": "object"});
    assert_eq!(
        malformed_tool_schema_excerpt(&bare),
        "{\"type\":\"object\"}"
    );
}

#[test]
fn correction_includes_expected_schema_and_unknown_tool_note() {
    let tools = vec![ToolDefinition::new(
        "capture",
        "Capture test input",
        json!({"type":"object","properties":{"value":{"type":"boolean"}},"required":["value"]}),
    )];
    let invalid = vec![MalformedToolCallInfo {
        name: "capture".into(),
        error: "Invalid tool call for 'capture': arguments must be a JSON object, got null.".into(),
    }];
    let reminder = Agent::malformed_tool_call_correction(&invalid, &tools);
    assert!(reminder.starts_with("<system-reminder>"));
    assert!(reminder.ends_with("</system-reminder>"));
    assert!(reminder.contains("nothing was executed"));
    assert!(reminder.contains("arguments must be a JSON object"));
    assert!(reminder.contains("required: value"));
    assert!(reminder.contains("value:boolean"));
    assert!(reminder.contains("Do not send null arguments"));

    let unknown = vec![MalformedToolCallInfo {
        name: "ghost".into(),
        error: "Invalid tool call for 'ghost': arguments must be a JSON object, got null.".into(),
    }];
    let reminder = Agent::malformed_tool_call_correction(&unknown, &tools);
    assert!(reminder.contains("'ghost' is not an available tool"));
}

#[test]
fn terminal_error_keeps_stable_prefix_and_actionable_guidance() {
    let message = Agent::malformed_tool_call_terminal_error(
        "glm-5.3",
        3,
        "Invalid tool call for 'write': arguments must be a JSON object, got null.",
    );
    assert!(message.starts_with(Agent::MALFORMED_TOOL_CALL_ERROR_PREFIX));
    assert!(message.starts_with("Invalid tool calls:"));
    assert!(message.contains("glm-5.3"));
    assert!(message.contains("3 consecutive rounds"));
    assert!(message.contains("arguments must be a JSON object"));
    assert!(message.contains("Re-send your message"));
    assert!(message.contains("/model"));
}

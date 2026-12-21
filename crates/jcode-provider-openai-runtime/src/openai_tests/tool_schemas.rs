// Purpose: Test strict schema conversion, normalized arguments and text that resembles a tool invocation.
// Invariants: Free-form schemas cannot be marked strict and quoted examples must remain ordinary assistant text.
// Outbound module/file tree:
// crates/jcode-provider-openai-runtime/src/openai_tests/tool_schemas.rs
// ├── crates/jcode-base/src/provider/openai_request.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/openai/stream.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests.rs
// ├── external: serde_json [test]
// └── external: std [test]

#[test]
fn test_build_tools_sets_strict_true() {
    let defs = vec![ToolDefinition {
        name: "bash".to_string(),
        description: "run shell".to_string(),
        input_schema: serde_json::json!({
            "type": "object",
            "required": ["command"],
            "properties": { "command": { "type": "string" } }
        }),
        defer_loading: false,
    }];
    let api_tools = build_tools(&defs);
    assert_eq!(api_tools.len(), 1);
    assert_eq!(api_tools[0]["strict"], serde_json::json!(true));
}

#[test]
fn test_build_tools_disables_strict_for_free_form_object_nodes() {
    let defs = vec![ToolDefinition {
        name: "batch".to_string(),
        description: "batch calls".to_string(),
        input_schema: serde_json::json!({
            "type": "object",
            "required": ["tool_calls"],
            "properties": {
                "tool_calls": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "required": ["tool", "parameters"],
                        "properties": {
                            "tool": { "type": "string" },
                            "parameters": { "type": "object" }
                        }
                    }
                }
            }
        }),
        defer_loading: false,
    }];
    let api_tools = build_tools(&defs);
    assert_eq!(api_tools.len(), 1);
    assert_eq!(api_tools[0]["strict"], serde_json::json!(false));
    assert_eq!(
        api_tools[0]["parameters"]["properties"]["tool_calls"]["items"]["properties"]["parameters"]
            ["type"],
        serde_json::json!("object")
    );
}

#[test]
fn test_build_tools_normalizes_object_schema_additional_properties() {
    let defs = vec![ToolDefinition {
        name: "edit".to_string(),
        description: "apply edit".to_string(),
        input_schema: serde_json::json!({
            "type": "object",
            "properties": {
                "path": { "type": "string" },
                "options": {
                    "type": "object",
                    "properties": {
                        "force": { "type": "boolean" }
                    }
                },
                "description": {
                    "type": "string"
                }
            },
            "required": ["path"]
        }),
        defer_loading: false,
    }];
    let api_tools = build_tools(&defs);
    assert_eq!(
        api_tools[0]["parameters"]["additionalProperties"],
        serde_json::json!(false)
    );
    assert_eq!(
        api_tools[0]["parameters"]["properties"]["options"]["additionalProperties"],
        serde_json::json!(false)
    );
    assert_eq!(
        api_tools[0]["parameters"]["required"],
        serde_json::json!(["description", "options", "path"])
    );
    assert_eq!(
        api_tools[0]["parameters"]["properties"]["description"]["type"],
        serde_json::json!(["string", "null"])
    );
}

#[test]
fn test_build_tools_rewrites_oneof_to_anyof_for_openai() {
    let defs = vec![ToolDefinition {
        name: "batch".to_string(),
        description: "batch calls".to_string(),
        input_schema: serde_json::json!({
            "type": "object",
            "required": ["tool_calls"],
            "properties": {
                "tool_calls": {
                    "type": "array",
                    "items": {
                        "oneOf": [
                            {
                                "type": "object",
                                "required": ["tool"],
                                "properties": {
                                    "tool": { "type": "string" }
                                }
                            }
                        ]
                    }
                }
            }
        }),
        defer_loading: false,
    }];
    let api_tools = build_tools(&defs);
    assert!(api_tools[0]["parameters"]["properties"]["tool_calls"]["items"]["oneOf"].is_null());
    assert_eq!(
        api_tools[0]["parameters"]["properties"]["tool_calls"]["items"]["anyOf"][0]["type"],
        serde_json::json!("object")
    );
}

#[test]
fn test_build_tools_keeps_strict_for_nested_anyof_object_branches_with_properties() {
    let defs = vec![ToolDefinition {
        name: "schedule".to_string(),
        description: "schedule work".to_string(),
        input_schema: serde_json::json!({
            "type": "object",
            "required": ["request"],
            "properties": { "request": {
            "type": "object",
            "required": ["task"],
            "anyOf": [
                {
                    "type": "object",
                    "required": ["wake_in_minutes"],
                    "properties": {
                        "wake_in_minutes": { "type": "integer" }
                    },
                    "additionalProperties": false
                },
                {
                    "type": "object",
                    "required": ["wake_at"],
                    "properties": {
                        "wake_at": { "type": "string" }
                    },
                    "additionalProperties": false
                }
            ],
            "properties": {
                "task": { "type": "string" },
                "wake_in_minutes": { "type": "integer" },
                "wake_at": { "type": "string" }
            }
        } } }),
        defer_loading: false,
    }];
    let api_tools = build_tools(&defs);
    assert_eq!(api_tools[0]["strict"], serde_json::json!(true));
    assert_eq!(
        api_tools[0]["parameters"]["properties"]["request"]["anyOf"][0]["additionalProperties"],
        serde_json::json!(false)
    );
    assert_eq!(
        api_tools[0]["parameters"]["properties"]["request"]["anyOf"][1]["additionalProperties"],
        serde_json::json!(false)
    );
}

#[test]
fn test_tool_call_example_in_completed_message_stays_text() {
    let text = "Status update\nassistant to=functions.batch commentary {}json\n{\"tool_calls\":[{\"tool\":\"read\",\"file_path\":\"src/main.rs\"}]}";
    let mut pending = VecDeque::new();
    let event = handle_openai_output_item(
        serde_json::json!({"type":"message", "content":[{"type":"output_text", "text":text}]}),
        &mut Default::default(),
        &mut false,
        &mut pending,
    );
    assert!(matches!(event, Some(StreamEvent::TextDelta(actual)) if actual == text));
    assert!(pending.is_empty());
}

#[test]
fn test_handle_openai_output_item_normalizes_null_arguments() {
    let item = serde_json::json!({
        "type": "function_call",
        "call_id": "call_1",
        "name": "bash",
        "arguments": "null",
    });
    let mut response_text = Default::default();
    let mut saw_thinking_delta = false;
    let mut pending = VecDeque::new();
    let first = handle_openai_output_item(
        item,
        &mut response_text,
        &mut saw_thinking_delta,
        &mut pending,
    )
    .expect("expected tool event");

    match first {
        StreamEvent::ToolUseStart { id, name } => {
            assert_eq!(id, "call_1");
            assert_eq!(name, "bash");
        }
        _ => panic!("expected ToolUseStart"),
    }
    match pending.pop_front() {
        Some(StreamEvent::ToolInputDeltaFor { id, delta }) => {
            assert_eq!(id, "call_1");
            assert_eq!(delta, "{}");
        }
        _ => panic!("expected ToolInputDeltaFor"),
    }
    assert!(
        matches!(pending.pop_front(), Some(StreamEvent::ToolUseEndFor { id }) if id == "call_1")
    );
}

#[test]
fn test_handle_openai_output_item_preserves_bright_pearl_fixture_as_text() {
    let item = serde_json::json!({
        "type": "message",
        "content": [{
            "type": "output_text",
            "text": BRIGHT_PEARL_WRAPPED_TOOL_CALL_FIXTURE,
        }],
    });

    let mut response_text = Default::default();
    let mut saw_thinking_delta = false;
    let mut pending = VecDeque::new();
    let mut events = Vec::new();

    if let Some(first) = handle_openai_output_item(
        item,
        &mut response_text,
        &mut saw_thinking_delta,
        &mut pending,
    ) {
        events.push(first);
    }
    while let Some(ev) = pending.pop_front() {
        events.push(ev);
    }

    let mut rendered = String::new();
    for event in events {
        match event {
            StreamEvent::TextDelta(text) => rendered.push_str(&text),
            other => panic!("assistant text must not become a tool event: {other:?}"),
        }
    }
    assert_eq!(rendered, BRIGHT_PEARL_WRAPPED_TOOL_CALL_FIXTURE);
}

#[test]
fn test_build_responses_input_rewrites_orphan_tool_output_as_user_message() {
    let messages = vec![ChatMessage::tool_result(
        "call_orphan",
        "orphan result",
        false,
    )];

    let items = build_responses_input(&messages);
    let mut saw_rewritten_message = false;

    for item in &items {
        assert_ne!(
            item.get("type").and_then(|v| v.as_str()),
            Some("function_call_output")
        );
        if item.get("type").and_then(|v| v.as_str()) == Some("message")
            && item.get("role").and_then(|v| v.as_str()) == Some("user")
            && let Some(content) = item.get("content").and_then(|v| v.as_array())
        {
            for part in content {
                if part.get("type").and_then(|v| v.as_str()) == Some("input_text") {
                    let text = part.get("text").and_then(|v| v.as_str()).unwrap_or("");
                    if text.contains("[Recovered orphaned tool output: call_orphan]")
                        && text.contains("orphan result")
                    {
                        saw_rewritten_message = true;
                    }
                }
            }
        }
    }

    assert!(saw_rewritten_message);
}

// Purpose: Check Responses input conversion and provide shared message and request builders.
// Invariants: Repair missing and early tool results without duplicating valid output or losing image context.
// Outbound module/file tree:
// crates/jcode-provider-openai-runtime/src/openai_tests/responses_input.rs
// ├── crates/jcode-base/src/provider/openai_request.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/response_request.rs
// └── external: serde_json [test]
// Inbound consuming file tree:
// crates/jcode-provider-openai-runtime/src/openai_tests/responses_input.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/opaque_recovery.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/persistent_budget_payloads.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/persistent_prefix.rs
// └── crates/jcode-provider-openai-runtime/src/openai_tests/request_options.rs

fn assistant_tool_use(id: &str, name: &str, input: serde_json::Value) -> ChatMessage {
    ChatMessage {
        role: Role::Assistant,
        content: vec![ContentBlock::ToolUse {
            id: id.to_string(),
            name: name.to_string(),
            input,
            thought_signature: None,
        }]
        .into(),
        timestamp: None,
        tool_duration_ms: None,
    }
}

fn user_text(text: &str) -> ChatMessage {
    ChatMessage {
        role: Role::User,
        content: vec![ContentBlock::Text {
            text: text.to_string(),
            cache_control: None,
        }]
        .into(),
        timestamp: None,
        tool_duration_ms: None,
    }
}

fn response_item_type(item: &serde_json::Value) -> Option<&str> {
    item.get("type").and_then(|v| v.as_str())
}

fn response_item_call_id(item: &serde_json::Value) -> Option<&str> {
    item.get("call_id").and_then(|v| v.as_str())
}

fn function_call_pos(items: &[serde_json::Value], call_id: &str) -> Option<usize> {
    items.iter().position(|item| {
        response_item_type(item) == Some("function_call")
            && response_item_call_id(item) == Some(call_id)
    })
}

fn function_call_output_pos(items: &[serde_json::Value], call_id: &str) -> Option<usize> {
    items.iter().position(|item| {
        response_item_type(item) == Some("function_call_output")
            && response_item_call_id(item) == Some(call_id)
    })
}

fn function_call_outputs(items: &[serde_json::Value], call_id: &str) -> Vec<String> {
    items
        .iter()
        .filter(|item| {
            response_item_type(item) == Some("function_call_output")
                && response_item_call_id(item) == Some(call_id)
        })
        .filter_map(|item| item.get("output").and_then(|v| v.as_str()))
        .map(str::to_string)
        .collect()
}

#[expect(
    clippy::too_many_arguments,
    reason = "test helper mirrors the request builder to keep call sites explicit"
)]
fn build_test_response_request(
    model_id: &str,
    is_chatgpt_mode: bool,
    max_output_tokens: Option<u32>,
    reasoning_effort: Option<&str>,
    service_tier: Option<&str>,
    prompt_cache_key: Option<&str>,
    prompt_cache_retention: Option<&str>,
    native_compaction_threshold: Option<usize>,
) -> serde_json::Value {
    OpenAIProvider::build_response_request(
        model_id,
        "system".to_string(),
        &[],
        &[],
        is_chatgpt_mode,
        max_output_tokens,
        reasoning_effort,
        service_tier,
        prompt_cache_key,
        prompt_cache_retention,
        native_compaction_threshold,
    )
}

#[test]
fn test_build_responses_input_injects_missing_tool_output() {
    let expected_missing = format!("[Error] {}", TOOL_OUTPUT_MISSING_TEXT);
    let messages = vec![
        user_text("hi"),
        assistant_tool_use("call_1", "bash", serde_json::json!({"command": "ls"})),
    ];

    let items = build_responses_input(&messages);
    assert!(function_call_pos(&items, "call_1").is_some());
    assert_eq!(
        function_call_outputs(&items, "call_1"),
        vec![expected_missing]
    );
}

#[test]
fn test_build_responses_input_preserves_tool_output() {
    let messages = vec![
        assistant_tool_use("call_1", "bash", serde_json::json!({"command": "ls"})),
        ChatMessage::tool_result("call_1", "ok", false),
    ];

    let items = build_responses_input(&messages);
    assert_eq!(function_call_outputs(&items, "call_1"), vec!["ok"]);
}

#[test]
fn test_build_responses_input_reorders_early_tool_output() {
    let messages = vec![
        ChatMessage::tool_result("call_1", "ok", false),
        assistant_tool_use("call_1", "bash", serde_json::json!({"command": "ls"})),
    ];

    let items = build_responses_input(&messages);
    let call_pos = function_call_pos(&items, "call_1");
    let output_pos = function_call_output_pos(&items, "call_1");

    assert!(call_pos.is_some());
    assert!(output_pos.is_some());
    assert!(output_pos.unwrap() > call_pos.unwrap());
    assert_eq!(function_call_outputs(&items, "call_1"), vec!["ok"]);
}

#[test]
fn test_build_responses_input_keeps_image_context_after_tool_output() {
    let messages = vec![
        assistant_tool_use(
            "call_1",
            "read",
            serde_json::json!({"file_path": "screenshot.png"}),
        ),
        ChatMessage {
            role: Role::User,
            content: vec![
                ContentBlock::ToolResult {
                    tool_use_id: "call_1".to_string(),
                    content: "Image: screenshot.png\nImage sent to model for vision analysis."
                        .to_string(),
                    is_error: None,
                },
                ContentBlock::Image {
                    media_type: "image/png".to_string(),
                    data: "ZmFrZQ==".to_string(),
                },
                ContentBlock::Text {
                    text:
                        "[Attached image associated with the preceding tool result: screenshot.png]"
                            .to_string(),
                    cache_control: None,
                },
            ]
            .into(),
            timestamp: None,
            tool_duration_ms: None,
        },
    ];

    let items = build_responses_input(&messages);
    let output_pos = function_call_output_pos(&items, "call_1");
    let mut image_msg_pos = None;

    for (idx, item) in items.iter().enumerate() {
        match response_item_type(item) {
            Some("message") if item.get("role").and_then(|v| v.as_str()) == Some("user") => {
                let Some(content) = item.get("content").and_then(|v| v.as_array()) else {
                    continue;
                };
                let has_image = content
                    .iter()
                    .any(|part| part.get("type").and_then(|v| v.as_str()) == Some("input_image"));
                let has_label = content.iter().any(|part| {
                    part.get("type").and_then(|v| v.as_str()) == Some("input_text")
                        && part
                            .get("text")
                            .and_then(|v| v.as_str())
                            .map(|text| text.contains("screenshot.png"))
                            .unwrap_or(false)
                });
                if has_image && has_label {
                    image_msg_pos = Some(idx);
                }
            }
            _ => {}
        }
    }

    assert_eq!(
        function_call_outputs(&items, "call_1"),
        vec!["Image: screenshot.png\nImage sent to model for vision analysis."]
    );
    assert!(output_pos.is_some(), "expected function call output item");
    assert!(
        image_msg_pos.is_some(),
        "expected follow-up user image message"
    );
    assert!(
        image_msg_pos.unwrap() > output_pos.unwrap(),
        "image context should stay after the tool output"
    );
}

#[test]
fn test_build_responses_input_replaces_oversized_native_compaction_with_text() {
    let oversized = "x"
        .repeat(jcode_base::provider::openai_request::OPENAI_ENCRYPTED_CONTENT_SAFE_MAX_CHARS + 1);
    let messages = vec![ChatMessage {
        role: Role::User,
        content: vec![ContentBlock::OpenAICompaction {
            encrypted_content: oversized,
        }]
        .into(),
        timestamp: None,
        tool_duration_ms: None,
    }];

    let items = build_responses_input(&messages);

    assert!(
        items
            .iter()
            .all(|item| response_item_type(item) != Some("compaction")),
        "oversized native compaction must not be sent to OpenAI"
    );
    let fallback = items
        .iter()
        .find(|item| response_item_type(item) == Some("message"))
        .expect("fallback text message should be present");
    let text = fallback["content"][0]["text"]
        .as_str()
        .expect("fallback message should contain text");
    assert!(text.contains("OpenAI native compaction state was discarded"));
    assert!(text.contains("safe replay limit"));
}

#[test]
fn test_build_responses_input_injects_only_missing_outputs() {
    let expected_missing = format!("[Error] {}", TOOL_OUTPUT_MISSING_TEXT);
    let messages = vec![
        assistant_tool_use("call_a", "bash", serde_json::json!({"command": "pwd"})),
        assistant_tool_use("call_b", "bash", serde_json::json!({"command": "whoami"})),
        ChatMessage::tool_result("call_b", "done", false),
    ];

    let items = build_responses_input(&messages);

    assert_eq!(
        function_call_outputs(&items, "call_a"),
        vec![expected_missing]
    );
    assert_eq!(function_call_outputs(&items, "call_b"), vec!["done"]);
}

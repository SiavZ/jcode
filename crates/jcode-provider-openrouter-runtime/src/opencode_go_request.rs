// Purpose: Select OpenCode Go and native Muse Responses routes and encode input and tools.
// Invariants: Limit protocol changes to eligible routes and preserve tool call IDs across history.
// Outbound module/file tree:
// crates/jcode-provider-openrouter-runtime/src/opencode_go_request.rs
// ├── crates/jcode-message-types/src/lib.rs
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openrouter-runtime/src/opencode_go_request.rs
// ├── crates/jcode-provider-openrouter-runtime/src/chat_completion.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib.rs
// └── crates/jcode-provider-openrouter-runtime/src/opencode_go_responses/tests.rs
use jcode_message_types::{ContentBlock, Message, Role, ToolDefinition, sanitize_tool_id};
use serde_json::Value;

/// Models currently documented by OpenCode Go as Responses API models.
const RESPONSES_MODELS: &[&str] = &[
    "grok-4.6",
    "grok-4.7",
    "gpt-5.6-luna",
    "gpt-6-luna",
    "muse-spark-1.3-contributor",
    "muse-spark-1.2-contributor",
];

pub(crate) fn model_uses_responses_api(
    api_base: &str,
    profile_id: Option<&str>,
    model: &str,
) -> bool {
    // Native Muse uses the same Responses wire as the official host. This is
    // separate from the OpenCode Go allowlist and never switches other Meta
    // profiles away from their configured Chat Completions transport.
    if profile_id == Some("muse-subscription") {
        return api_base.trim_end_matches('/') == "https://api.meta.ai/v1";
    }
    let is_go_profile = profile_id.is_some_and(|id| id.eq_ignore_ascii_case("opencode-go"));
    let is_go_endpoint = api_base
        .to_ascii_lowercase()
        .contains("opencode.ai/zen/go/");
    (is_go_profile || is_go_endpoint)
        && RESPONSES_MODELS
            .iter()
            .any(|candidate| candidate.eq_ignore_ascii_case(model.trim()))
}

pub(crate) fn build_request(
    messages: &[Message],
    tools: &[ToolDefinition],
    system: &str,
    model: &str,
    reasoning_effort: Option<&str>,
    max_output_tokens: Option<u32>,
    sanitize_schema: impl Fn(&Value) -> Value,
) -> Value {
    let input = build_input(messages);
    let mut request = serde_json::json!({
        "model": model,
        "input": input,
        "stream": true,
    });

    if !system.is_empty() {
        request["instructions"] = Value::String(system.to_string());
    }
    if let Some(effort) = reasoning_effort.filter(|value| *value != "none") {
        request["reasoning"] = serde_json::json!({ "effort": effort });
    }
    if let Some(max_output_tokens) = max_output_tokens {
        request["max_output_tokens"] = serde_json::json!(max_output_tokens);
    }
    if !tools.is_empty() {
        request["tools"] = Value::Array(
            tools
                .iter()
                .map(|tool| {
                    serde_json::json!({
                        "type": "function",
                        "name": tool.name,
                        "description": tool.description,
                        "parameters": sanitize_schema(&tool.input_schema),
                        "strict": false,
                    })
                })
                .collect(),
        );
    }

    request
}

fn build_input(messages: &[Message]) -> Vec<Value> {
    let mut input = Vec::new();
    for message in messages {
        match message.role {
            Role::User => {
                let mut content = Vec::new();
                for block in &message.content {
                    match block {
                        ContentBlock::Text { text, .. } => {
                            content.push(serde_json::json!({
                                "type": "input_text",
                                "text": text,
                            }));
                        }
                        ContentBlock::Image { media_type, data } => {
                            content.push(serde_json::json!({
                                "type": "input_image",
                                "image_url": format!("data:{media_type};base64,{data}"),
                            }));
                        }
                        ContentBlock::ToolResult {
                            tool_use_id,
                            content,
                            is_error,
                        } => {
                            input.push(serde_json::json!({
                                "type": "function_call_output",
                                "call_id": sanitize_tool_id(tool_use_id),
                                "output": if is_error == &Some(true) {
                                    format!("[Error] {content}")
                                } else {
                                    content.clone()
                                },
                            }));
                        }
                        _ => {}
                    }
                }
                if !content.is_empty() {
                    input.push(serde_json::json!({
                        "type": "message",
                        "role": "user",
                        "content": content,
                    }));
                }
            }
            Role::Assistant => {
                for block in &message.content {
                    match block {
                        ContentBlock::Text { text, .. } => input.push(serde_json::json!({
                            "type": "message",
                            "role": "assistant",
                            "content": [{ "type": "output_text", "text": text }],
                        })),
                        ContentBlock::ToolUse {
                            id,
                            name,
                            input: arguments,
                            ..
                        } => {
                            let arguments = if arguments.is_object() {
                                serde_json::to_string(arguments)
                                    .unwrap_or_else(|_| "{}".to_string())
                            } else {
                                "{}".to_string()
                            };
                            input.push(serde_json::json!({
                                "type": "function_call",
                                "call_id": sanitize_tool_id(id),
                                "name": name,
                                "arguments": arguments,
                            }));
                        }
                        _ => {}
                    }
                }
            }
        }
    }
    input
}

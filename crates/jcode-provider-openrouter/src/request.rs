// Purpose: Translate turns, images, reasoning and signed tool calls into OpenRouter messages and normalize tool schemas.
// Invariants: Preserve thought signatures and cache directives, recover unmatched output as user text and enforce model input capabilities.
// Outbound module/file tree:
// crates/jcode-provider-openrouter/src/request.rs
// ├── crates/jcode-logging/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-openrouter/src/request/request_tests.rs
// ├── crates/jcode-provider-openrouter/src/request/sanitize_schema_tests.rs
// ├── crates/jcode-provider-openrouter/src/request/tool_outputs.rs
// ├── crates/jcode-schema-dialect/src/lib.rs
// ├── crates/jcode-schema-dialect/src/registry.rs
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openrouter/src/request.rs
// ├── crates/jcode-provider-gemini-runtime/tests/every_provider_sends_clean_schemas.rs
// ├── crates/jcode-provider-openrouter-runtime/src/chat_completion.rs
// ├── crates/jcode-provider-openrouter/src/lib.rs
// ├── crates/jcode-provider-openrouter/src/request/request_tests.rs
// └── crates/jcode-provider-openrouter/src/request/sanitize_schema_tests.rs
use jcode_message_types::{
    ContentBlock, Message, Role, TOOL_OUTPUT_MISSING_TEXT, sanitize_tool_id,
};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

/// Normalize a tool `parameters` JSON schema for whichever upstream OpenRouter
/// routes the model to.
///
/// OpenRouter forwards to Anthropic, Vertex, Bedrock, LM Studio and others, so
/// it must satisfy the strictest of them: object schemas need a `properties` key
/// (LM Studio, #446) and top-level combiners are rejected by the
/// Anthropic-family backends (#495).
///
/// The subset, the recursion, and the structural rewrites live in
/// `jcode-schema-dialect` so every provider shares one implementation and one
/// set of regression tests. Delegating here also strips constructs the previous
/// hand-written version forwarded (`propertyNames`, `uniqueItems`), which the
/// same upstreams reject when they reach them.
pub fn sanitize_tool_parameters_schema(schema: &Value) -> Value {
    jcode_schema_dialect::normalize(schema, &jcode_schema_dialect::registry::OPENROUTER)
}

fn orphan_tool_output_to_user_message(
    tool_use_id: &str,
    output: &str,
    missing_output: &str,
) -> Option<Value> {
    let output = output.trim();
    if output.is_empty() || output == missing_output {
        return None;
    }

    Some(serde_json::json!({
        "role": "user",
        "content": format!(
            "[Recovered orphaned tool output: {}]\n{}",
            sanitize_tool_id(tool_use_id),
            output
        )
    }))
}

/// Build OpenAI-compatible chat `messages` for OpenRouter/direct compatible providers.
///
/// This stays in the OpenRouter leaf crate so provider-specific message normalization,
/// tool-call repair, and reasoning-content compatibility do not type-check inside
/// `jcode-base` on every provider edit. The runtime rejects unsupported videos
/// before dispatching to this or any alternate request builder.
pub fn build_chat_messages(
    messages: &[Message],
    system: &str,
    allow_reasoning: bool,
    include_reasoning_content: bool,
    allow_image_input: bool,
) -> Vec<Value> {
    // Build messages in OpenAI format
    let mut api_messages = Vec::new();

    // Add system message if provided
    if !system.is_empty() {
        api_messages.push(serde_json::json!({
            "role": "system",
            "content": system
        }));
    }

    let content_from_parts = |parts: Vec<Value>| -> Option<Value> {
        if parts.is_empty() {
            return None;
        }
        if parts.len() == 1 {
            let part = &parts[0];
            let has_cache = part.get("cache_control").is_some();
            if !has_cache && let Some(text) = part.get("text").and_then(|v| v.as_str()) {
                return Some(serde_json::json!(text));
            }
        }
        Some(Value::Array(parts))
    };

    let mut tool_result_last_pos: HashMap<String, usize> = HashMap::new();
    for (idx, msg) in messages.iter().enumerate() {
        if let Role::User = msg.role {
            for block in &msg.content {
                if let ContentBlock::ToolResult { tool_use_id, .. } = block {
                    tool_result_last_pos.insert(tool_use_id.clone(), idx);
                }
            }
        }
    }

    let missing_output = format!("[Error] {}", TOOL_OUTPUT_MISSING_TEXT);
    let mut injected_missing = 0usize;
    let mut delayed_results = 0usize;
    let mut skipped_results = 0usize;
    let mut tool_calls_seen: HashSet<String> = HashSet::new();
    let mut pending_tool_results: HashMap<String, String> = HashMap::new();
    let mut used_tool_results: HashSet<String> = HashSet::new();

    // Convert messages
    for (idx, msg) in messages.iter().enumerate() {
        match msg.role {
            Role::User => {
                let mut pending_user_parts: Vec<Value> = Vec::new();
                for block in &msg.content {
                    match block {
                        ContentBlock::Text {
                            text,
                            cache_control,
                        } => {
                            let mut part = serde_json::json!({
                                "type": "text",
                                "text": text
                            });
                            if let Some(cache_control) = cache_control {
                                part["cache_control"] =
                                    serde_json::to_value(cache_control).unwrap_or(Value::Null);
                            }
                            pending_user_parts.push(part);
                        }
                        ContentBlock::Image { media_type, data } => {
                            if allow_image_input {
                                pending_user_parts.push(serde_json::json!({
                                    "type": "image_url",
                                    "image_url": {
                                        "url": format!("data:{};base64,{}", media_type, data)
                                    }
                                }));
                            } else {
                                pending_user_parts.push(serde_json::json!({
                                    "type": "text",
                                    "text": format!(
                                        "[Image omitted: this provider/model does not support image input; media_type={}]",
                                        media_type
                                    )
                                }));
                            }
                        }
                        ContentBlock::Video { media_type, data } => {
                            // OpenRouter Chat Completions uses a nested URL, unlike
                            // the flat `input_video` shape on the Responses API.
                            let media_type = match media_type.as_str() {
                                "video/quicktime" => "video/mov",
                                "video/mpg" => "video/mpeg",
                                other => other,
                            };
                            pending_user_parts.push(serde_json::json!({
                                "type": "video_url",
                                "video_url": {"url": format!("data:{media_type};base64,{data}")}
                            }));
                        }
                        ContentBlock::ToolResult {
                            tool_use_id,
                            content,
                            is_error,
                        } => {
                            if let Some(content) =
                                content_from_parts(std::mem::take(&mut pending_user_parts))
                            {
                                api_messages.push(serde_json::json!({
                                    "role": "user",
                                    "content": content
                                }));
                            }

                            if used_tool_results.contains(tool_use_id) {
                                skipped_results += 1;
                                continue;
                            }
                            let output = if is_error == &Some(true) {
                                format!("[Error] {}", content)
                            } else {
                                content.clone()
                            };
                            if tool_calls_seen.contains(tool_use_id) {
                                api_messages.push(serde_json::json!({
                                    "role": "tool",
                                    "tool_call_id": sanitize_tool_id(tool_use_id),
                                    "content": output
                                }));
                                used_tool_results.insert(tool_use_id.clone());
                            } else if pending_tool_results.contains_key(tool_use_id) {
                                skipped_results += 1;
                            } else {
                                pending_tool_results.insert(tool_use_id.clone(), output);
                                delayed_results += 1;
                            }
                        }
                        _ => {}
                    }
                }

                if let Some(content) = content_from_parts(std::mem::take(&mut pending_user_parts)) {
                    api_messages.push(serde_json::json!({
                        "role": "user",
                        "content": content
                    }));
                }
            }
            Role::Assistant => {
                let mut text_content = String::new();
                let mut reasoning_content = String::new();
                let mut tool_calls = Vec::new();
                let mut post_tool_outputs: Vec<(String, String)> = Vec::new();
                let mut missing_tool_outputs: Vec<String> = Vec::new();

                for block in &msg.content {
                    match block {
                        ContentBlock::Text { text, .. } => {
                            text_content.push_str(text);
                        }
                        ContentBlock::Reasoning { text } => {
                            reasoning_content.push_str(text);
                        }
                        ContentBlock::ToolUse {
                            id,
                            name,
                            input,
                            thought_signature,
                        } => {
                            let args = if input.is_object() {
                                serde_json::to_string(input).unwrap_or_default()
                            } else {
                                "{}".to_string()
                            };
                            let mut tool_call = serde_json::json!({
                                "id": sanitize_tool_id(id),
                                "type": "function",
                                "function": {
                                    "name": name,
                                    "arguments": args
                                }
                            });
                            if let Some(signature) = thought_signature {
                                tool_call["extra_content"] = serde_json::json!({
                                    "google": { "thought_signature": signature }
                                });
                            }
                            tool_calls.push(tool_call);
                            tool_calls_seen.insert(id.clone());
                            if let Some(output) = pending_tool_results.remove(id) {
                                post_tool_outputs.push((id.clone(), output));
                                used_tool_results.insert(id.clone());
                            } else {
                                let has_future_output = tool_result_last_pos
                                    .get(id)
                                    .map(|pos| *pos > idx)
                                    .unwrap_or(false);
                                if !has_future_output {
                                    missing_tool_outputs.push(id.clone());
                                    used_tool_results.insert(id.clone());
                                }
                            }
                        }
                        _ => {}
                    }
                }

                let mut assistant_msg = serde_json::json!({
                    "role": "assistant",
                });

                if !text_content.is_empty() {
                    assistant_msg["content"] = serde_json::json!(text_content);
                }

                if !tool_calls.is_empty() {
                    assistant_msg["tool_calls"] = serde_json::json!(tool_calls);
                }

                let has_reasoning_content = !reasoning_content.is_empty();
                if allow_reasoning
                    && (include_reasoning_content || has_reasoning_content)
                    && (has_reasoning_content || !tool_calls.is_empty())
                {
                    let reasoning_payload = if has_reasoning_content {
                        reasoning_content.clone()
                    } else {
                        " ".to_string()
                    };
                    assistant_msg["reasoning_content"] = serde_json::json!(reasoning_payload);
                }

                let has_text_content = !text_content.is_empty();
                let has_tool_calls = !tool_calls.is_empty();

                // OpenAI-compatible providers require every assistant
                // message to carry `content` or `tool_calls`. An
                // interrupted turn can persist only a reasoning block; if
                // the provider does not accept a standalone
                // `reasoning_content` field (so it was not set above), this
                // would serialize to a bare `{"role":"assistant"}` and make
                // providers like DeepSeek reject the entire request with
                // 400 "Invalid assistant message: content or tool_calls
                // must be set", permanently wedging the session (issue
                // #321). Guarantee validity: when there is no text/tool
                // payload, only keep the turn if a provider-accepted
                // `reasoning_content` field is present, and in that case add
                // an explicit empty `content` so strict validators still
                // accept it. Otherwise drop the empty interrupted-thinking
                // artifact entirely (no tool outputs are possible without
                // tool calls).
                let keep_assistant_message = if has_text_content || has_tool_calls {
                    true
                } else if assistant_msg.get("reasoning_content").is_some() {
                    assistant_msg["content"] = serde_json::json!("");
                    true
                } else {
                    false
                };

                if keep_assistant_message {
                    api_messages.push(assistant_msg);

                    for (tool_call_id, output) in post_tool_outputs {
                        api_messages.push(serde_json::json!({
                            "role": "tool",
                            "tool_call_id": sanitize_tool_id(&tool_call_id),
                            "content": output
                        }));
                    }

                    if !missing_tool_outputs.is_empty() {
                        injected_missing += missing_tool_outputs.len();
                        for missing_id in missing_tool_outputs {
                            api_messages.push(serde_json::json!({
                                "role": "tool",
                                "tool_call_id": sanitize_tool_id(&missing_id),
                                "content": missing_output
                            }));
                        }
                    }
                }
            }
        }
    }

    if delayed_results > 0 {
        jcode_logging::info(&format!(
            "[openrouter] Delayed {} tool output(s) to preserve call ordering",
            delayed_results
        ));
    }

    let mut rewritten_pending_orphans = 0usize;
    if !pending_tool_results.is_empty() {
        let mut pending_entries: Vec<(String, String)> = std::mem::take(&mut pending_tool_results)
            .into_iter()
            .collect();
        pending_entries.sort_by(|a, b| a.0.cmp(&b.0));
        for (tool_use_id, output) in pending_entries {
            if let Some(message) =
                orphan_tool_output_to_user_message(&tool_use_id, &output, &missing_output)
            {
                api_messages.push(message);
                rewritten_pending_orphans += 1;
            } else {
                skipped_results += 1;
            }
        }
    }

    if injected_missing > 0 {
        jcode_logging::info(&format!(
            "[openrouter] Injected {} synthetic tool output(s) to prevent API error",
            injected_missing
        ));
    }
    if rewritten_pending_orphans > 0 {
        jcode_logging::info(&format!(
            "[openrouter] Rewrote {} pending orphaned tool output(s) as user messages",
            rewritten_pending_orphans
        ));
    }
    if skipped_results > 0 {
        jcode_logging::info(&format!(
            "[openrouter] Filtered {} orphaned tool result(s) to prevent API error",
            skipped_results
        ));
    }

    tool_outputs::normalize(api_messages, allow_reasoning, &missing_output)
}

mod tool_outputs;

#[cfg(test)]
mod request_tests;
#[cfg(test)]
mod sanitize_schema_tests;

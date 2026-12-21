// Purpose: Convert stored chat turns into Responses input with bounded compaction replay and optional hosted search downgrade.
// Invariants: Preserve native reasoning without output-only status, repair tool output order and report discarded compaction through the logger.
// Outbound module/file tree:
// crates/jcode-provider-openai/src/request.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-message-types/src/provider_native.rs
// ├── crates/jcode-provider-openai/src/request/outputs.rs
// ├── crates/jcode-provider-openai/src/request/tests.rs
// ├── crates/jcode-provider-openai/src/request/tools.rs
// ├── crates/jcode-provider-openai/src/request_normalization_tests.rs
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openai/src/request.rs
// ├── crates/jcode-provider-copilot-runtime/src/canonical_payload_tests.rs
// ├── crates/jcode-provider-copilot-runtime/src/lib.rs
// ├── crates/jcode-provider-gemini-runtime/tests/every_provider_sends_clean_schemas.rs
// ├── crates/jcode-provider-gemini-runtime/tests/mcp_schema_end_to_end.rs
// ├── crates/jcode-provider-openai-runtime/src/native_web_search.rs
// ├── crates/jcode-provider-openai/src/lib.rs
// ├── crates/jcode-provider-openai/src/request/tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/azure_responses.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state.rs
// └── crates/jcode-tui/src/tui/app/helpers.rs
use jcode_message_types::{
    ContentBlock, Message as ChatMessage, Role, TOOL_OUTPUT_MISSING_TEXT, sanitize_tool_id,
};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::Ordering;

mod outputs;
mod tools;

pub use outputs::OpenAiRequestLogLevel;
use outputs::{REWRITTEN_ORPHAN_TOOL_OUTPUTS, orphan_tool_output_to_user_message, reorder_outputs};
pub use tools::{build_tool, build_tools, insert_additional_tools};

/// OpenAI rejects `input[*].encrypted_content` strings above this size.
pub const OPENAI_ENCRYPTED_CONTENT_PROVIDER_MAX_CHARS: usize = 10_485_760;

/// Stay below the provider hard limit so JSON escaping/near-boundary changes do
/// not brick a session on the next replay.
pub const OPENAI_ENCRYPTED_CONTENT_SAFE_MAX_CHARS: usize = 9_500_000;

pub fn openai_encrypted_content_is_sendable(encrypted_content: &str) -> bool {
    encrypted_content.len() <= OPENAI_ENCRYPTED_CONTENT_SAFE_MAX_CHARS
}

pub fn openai_encrypted_content_fallback_summary(encrypted_content_len: usize) -> String {
    format!(
        "OpenAI native compaction state was discarded because its encrypted payload was {} chars, above Jcode's safe replay limit of {} chars (provider hard limit: {} chars). Earlier compacted details may be unavailable; use the recent visible messages and session search/tools if exact prior details are needed.",
        encrypted_content_len,
        OPENAI_ENCRYPTED_CONTENT_SAFE_MAX_CHARS,
        OPENAI_ENCRYPTED_CONTENT_PROVIDER_MAX_CHARS,
    )
}

pub fn is_openai_encrypted_content_too_large_error(error: &str) -> bool {
    let lower = error.to_ascii_lowercase();
    lower.contains("encrypted_content")
        && (lower.contains("string_above_max_length")
            || lower.contains("string too long")
            || lower.contains("maximum length")
            || lower.contains("large_string_param")
            || lower.contains("largestringparam"))
}

pub fn build_responses_input(messages: &[ChatMessage]) -> Vec<Value> {
    build_responses_input_with_logger(messages, |_, _| {})
}

/// Replace stored hosted-search `web_search_call` items with their labelled
/// text summary. Used when the request does not declare the hosted
/// `web_search` tool (native search off, Codex model, custom gateway, Copilot,
/// compaction), so the request never carries hosted-tool history it does not
/// declare.
pub fn downgrade_web_search_calls(input: &mut [Value]) {
    use jcode_message_types::provider_native::{
        PROVIDER_NATIVE_OPENAI, provider_native_text_fallback,
    };
    for item in input.iter_mut() {
        if item.get("type").and_then(Value::as_str) != Some("web_search_call") {
            continue;
        }
        let text = provider_native_text_fallback(PROVIDER_NATIVE_OPENAI, item, None)
            .unwrap_or_else(|| "[web_search] (earlier provider-side search)".to_string());
        *item = serde_json::json!({
            "type": "message",
            "role": "assistant",
            "content": [{ "type": "output_text", "text": text }]
        });
    }
}

pub fn build_responses_input_with_logger(
    messages: &[ChatMessage],
    logger: impl FnMut(OpenAiRequestLogLevel, &str),
) -> Vec<Value> {
    build_responses_input_for_route(messages, false, logger)
}

/// Keep captured timing only on a native Persistent route. Never pass arbitrary
/// native items (in particular configuration changes) through from history.
pub fn build_responses_input_for_route(
    messages: &[ChatMessage],
    persistent: bool,
    logger: impl FnMut(OpenAiRequestLogLevel, &str),
) -> Vec<Value> {
    build_responses_input_with_media(messages, persistent, false, logger)
}

/// Keep cache keys stable across replay but distinct when a clip is replaced.
/// No path, MIME or file content belongs in a client video reference.
pub fn video_id(data: &str) -> String {
    format!(
        "clip_{:016x}",
        jcode_provider_core::fingerprint::stable_hash_str(data)
    )
}

pub fn build_responses_input_with_media(
    messages: &[ChatMessage],
    persistent: bool,
    video: bool,
    mut logger: impl FnMut(OpenAiRequestLogLevel, &str),
) -> Vec<Value> {
    let missing_output = format!("[Error] {}", TOOL_OUTPUT_MISSING_TEXT);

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

    let mut items = Vec::new();
    let mut open_calls: HashSet<String> = HashSet::new();
    let mut pending_outputs: HashMap<String, String> = HashMap::new();
    let mut used_outputs: HashSet<String> = HashSet::new();
    let mut skipped_results = 0usize;
    let mut delayed_results = 0usize;
    let mut injected_missing = 0usize;

    for (idx, msg) in messages.iter().enumerate() {
        match msg.role {
            Role::User => {
                let mut content_parts: Vec<serde_json::Value> = Vec::new();
                for block in &msg.content {
                    match block {
                        ContentBlock::Video { data, .. } => {
                            content_parts.push(if video {
                                serde_json::json!({
                                    "type": "input_video_reference", "execution": "client",
                                    "video_id": video_id(data)
                                })
                            } else {
                                serde_json::json!({"type": "input_text", "text": "[Video attachment omitted]"})
                            });
                        }
                        ContentBlock::Image { media_type, data } => {
                            content_parts.push(serde_json::json!({
                                "type": "input_image",
                                "image_url": format!("data:{};base64,{}", media_type, data)
                            }));
                        }
                        ContentBlock::Text { text, .. } => {
                            content_parts.push(serde_json::json!({
                                "type": "input_text",
                                "text": text
                            }));
                        }
                        ContentBlock::OpenAICompaction { encrypted_content } => {
                            if !content_parts.is_empty() {
                                items.push(serde_json::json!({
                                    "type": "message",
                                    "role": "user",
                                    "content": std::mem::take(&mut content_parts)
                                }));
                            }
                            if openai_encrypted_content_is_sendable(encrypted_content) {
                                items.push(serde_json::json!({
                                    "type": "compaction",
                                    "encrypted_content": encrypted_content,
                                }));
                            } else {
                                logger(
                                    OpenAiRequestLogLevel::Warn,
                                    &format!(
                                        "[openai] Dropping oversized native compaction payload before request build ({} chars > safe limit {} chars)",
                                        encrypted_content.len(),
                                        OPENAI_ENCRYPTED_CONTENT_SAFE_MAX_CHARS,
                                    ),
                                );
                                items.push(serde_json::json!({
                                    "type": "message",
                                    "role": "user",
                                    "content": [{
                                        "type": "input_text",
                                        "text": openai_encrypted_content_fallback_summary(encrypted_content.len()),
                                    }]
                                }));
                            }
                        }
                        ContentBlock::ToolResult {
                            tool_use_id,
                            content,
                            is_error,
                        } => {
                            if !content_parts.is_empty() {
                                items.push(serde_json::json!({
                                    "type": "message",
                                    "role": "user",
                                    "content": std::mem::take(&mut content_parts)
                                }));
                            }
                            if used_outputs.contains(tool_use_id.as_str()) {
                                skipped_results += 1;
                                continue;
                            }
                            let output = if is_error == &Some(true) {
                                format!("[Error] {}", content)
                            } else {
                                content.clone()
                            };
                            if open_calls.contains(tool_use_id.as_str()) {
                                items.push(serde_json::json!({
                                    "type": "function_call_output",
                                    "call_id": sanitize_tool_id(tool_use_id),
                                    "output": output
                                }));
                                open_calls.remove(tool_use_id.as_str());
                                used_outputs.insert(tool_use_id.clone());
                            } else if pending_outputs.contains_key(tool_use_id.as_str()) {
                                skipped_results += 1;
                            } else {
                                pending_outputs.insert(tool_use_id.clone(), output);
                                delayed_results += 1;
                            }
                        }
                        _ => {}
                    }
                }
                if !content_parts.is_empty() {
                    items.push(serde_json::json!({
                        "type": "message",
                        "role": "user",
                        "content": content_parts
                    }));
                }
            }
            Role::Assistant => {
                let start = items.len();
                for block in &msg.content {
                    match block {
                        ContentBlock::ProviderNative { provider, item } => {
                            use jcode_message_types::provider_native;
                            let openai = provider == provider_native::PROVIDER_NATIVE_OPENAI;
                            if openai
                                && (item["type"] == "web_search_call"
                                    || (persistent && provider_native::is_openai_timing_item(item)))
                            {
                                items.push(item.clone());
                            } else if openai
                                && persistent
                                && item["type"] == provider_native::OPENAI_MESSAGE_PHASE
                            {
                                // The marker follows the text at output_item.done. Do
                                // not let an empty message change an earlier answer.
                                if let Some(last) = items[start..].last_mut()
                                    && last["role"] == "assistant"
                                    && last.get("phase").is_none()
                                    && matches!(
                                        item["phase"].as_str(),
                                        Some("commentary" | "final_answer")
                                    )
                                {
                                    last["phase"] = item["phase"].clone();
                                }
                            } else if let Some(text) =
                                provider_native::provider_native_text_fallback(provider, item, None)
                            {
                                items.push(serde_json::json!({
                                    "type": "message",
                                    "role": "assistant",
                                    "content": [{ "type": "output_text", "text": text }]
                                }));
                            }
                        }
                        ContentBlock::Text { text, .. } => {
                            items.push(serde_json::json!({
                                "type": "message",
                                "role": "assistant",
                                "content": [{ "type": "output_text", "text": text }]
                            }));
                        }
                        ContentBlock::OpenAIReasoning {
                            id,
                            summary,
                            encrypted_content,
                            ..
                        } => {
                            let mut item = serde_json::json!({
                                "type": "reasoning",
                                "id": id,
                                "summary": summary
                                    .iter()
                                    .map(|text| serde_json::json!({
                                        "type": "summary_text",
                                        "text": text,
                                    }))
                                    .collect::<Vec<_>>(),
                            });
                            if let Some(encrypted_content) = encrypted_content {
                                item["encrypted_content"] = serde_json::json!(encrypted_content);
                            }
                            items.push(item);
                        }
                        ContentBlock::ToolUse {
                            id, name, input, ..
                        } => {
                            let arguments = if input.is_object() {
                                serde_json::to_string(&input).unwrap_or_default()
                            } else {
                                "{}".to_string()
                            };
                            items.push(serde_json::json!({
                                "type": "function_call",
                                "name": name,
                                "arguments": arguments,
                                "call_id": sanitize_tool_id(id)
                            }));

                            if let Some(output) = pending_outputs.remove(id.as_str()) {
                                items.push(serde_json::json!({
                                    "type": "function_call_output",
                                    "call_id": sanitize_tool_id(id),
                                    "output": output
                                }));
                                used_outputs.insert(id.clone());
                            } else {
                                let has_future_output = tool_result_last_pos
                                    .get(id)
                                    .map(|pos| *pos > idx)
                                    .unwrap_or(false);
                                if has_future_output {
                                    open_calls.insert(id.clone());
                                } else {
                                    injected_missing += 1;
                                    items.push(serde_json::json!({
                                        "type": "function_call_output",
                                        "call_id": sanitize_tool_id(id),
                                        "output": missing_output
                                    }));
                                    used_outputs.insert(id.clone());
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    for call_id in open_calls {
        if used_outputs.contains(&call_id) {
            continue;
        }
        if let Some(output) = pending_outputs.remove(&call_id) {
            items.push(serde_json::json!({
                "type": "function_call_output",
                "call_id": sanitize_tool_id(&call_id),
                "output": output
            }));
        } else {
            injected_missing += 1;
            items.push(serde_json::json!({
                "type": "function_call_output",
                "call_id": sanitize_tool_id(&call_id),
                "output": missing_output
            }));
        }
    }

    if delayed_results > 0 {
        logger(
            OpenAiRequestLogLevel::Info,
            &format!(
                "[openai] Delayed {} tool output(s) to preserve call ordering",
                delayed_results
            ),
        );
    }

    let mut rewritten_pending_orphans = 0usize;
    if !pending_outputs.is_empty() {
        let mut pending_entries: Vec<(String, String)> =
            std::mem::take(&mut pending_outputs).into_iter().collect();
        pending_entries.sort_by(|a, b| a.0.cmp(&b.0));
        for (call_id, output) in pending_entries {
            let orphan_item = serde_json::json!({
                "type": "function_call_output",
                "call_id": sanitize_tool_id(&call_id),
                "output": output,
            });
            if let Some(message_item) =
                orphan_tool_output_to_user_message(&orphan_item, &missing_output)
            {
                items.push(message_item);
                rewritten_pending_orphans += 1;
            } else {
                skipped_results += 1;
            }
        }
    }

    if injected_missing > 0 {
        logger(
            OpenAiRequestLogLevel::Info,
            &format!(
                "[openai] Injected {} synthetic tool output(s) to prevent API error",
                injected_missing
            ),
        );
    }
    if rewritten_pending_orphans > 0 {
        let total = REWRITTEN_ORPHAN_TOOL_OUTPUTS
            .fetch_add(rewritten_pending_orphans as u64, Ordering::Relaxed)
            + rewritten_pending_orphans as u64;
        logger(
            OpenAiRequestLogLevel::Info,
            &format!(
                "[openai] Rewrote {} pending orphaned tool output(s) as user messages (total={})",
                rewritten_pending_orphans, total
            ),
        );
    }
    if skipped_results > 0 {
        logger(
            OpenAiRequestLogLevel::Info,
            &format!(
                "[openai] Filtered {} orphaned tool result(s) to prevent API error",
                skipped_results
            ),
        );
    }

    let mut output_ids: HashSet<String> = HashSet::new();
    for item in &items {
        if item.get("type").and_then(|v| v.as_str()) == Some("function_call_output")
            && let Some(call_id) = item.get("call_id").and_then(|v| v.as_str())
        {
            output_ids.insert(call_id.to_string());
        }
    }

    let mut normalized: Vec<Value> = Vec::with_capacity(items.len());
    let mut extra_injected = 0;
    for item in items {
        let is_call = matches!(
            item.get("type").and_then(|v| v.as_str()),
            Some("function_call") | Some("custom_tool_call")
        );
        let call_id = item
            .get("call_id")
            .and_then(|v| v.as_str())
            .map(|v| v.to_string());

        normalized.push(item);

        if is_call
            && let Some(call_id) = call_id
            && !output_ids.contains(&call_id)
        {
            extra_injected += 1;
            output_ids.insert(call_id.clone());
            normalized.push(serde_json::json!({
                "type": "function_call_output",
                "call_id": call_id,
                "output": missing_output
            }));
        }
    }

    if extra_injected > 0 {
        logger(
            OpenAiRequestLogLevel::Info,
            &format!(
                "[openai] Safety-injected {} missing tool output(s) at request build",
                extra_injected
            ),
        );
    }

    reorder_outputs(normalized, &missing_output, logger)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "request_normalization_tests.rs"]
mod normalization_tests;

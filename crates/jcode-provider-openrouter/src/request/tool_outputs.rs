// Purpose: Normalize reasoning fields and place one matching output after each assistant tool call.
// Invariants: Consume real repeated outputs in FIFO order before using a missing-output placeholder and discard displaced tool rows.
// Outbound module/file tree:
// crates/jcode-provider-openrouter/src/request/tool_outputs.rs
// ├── crates/jcode-logging/src/lib.rs
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openrouter/src/request/tool_outputs.rs
// └── crates/jcode-provider-openrouter/src/request.rs
use serde_json::Value;
use std::collections::{HashMap, HashSet, VecDeque};

pub(super) fn normalize(
    mut api_messages: Vec<Value>,
    allow_reasoning: bool,
    missing_output: &str,
) -> Vec<Value> {
    // Safety pass: ensure tool-call messages include reasoning_content (when allowed)
    // and that every tool call has a matching tool output after it.
    let mut outputs_after: HashSet<String> = HashSet::new();
    let mut missing_by_index: Vec<Vec<String>> = vec![Vec::new(); api_messages.len()];

    for (idx, msg) in api_messages.iter().enumerate().rev() {
        let role = msg.get("role").and_then(|v| v.as_str()).unwrap_or("");
        if role == "tool" {
            if let Some(id) = msg.get("tool_call_id").and_then(|v| v.as_str()) {
                outputs_after.insert(id.to_string());
            }
            continue;
        }

        if role == "assistant"
            && let Some(tool_calls) = msg.get("tool_calls").and_then(|v| v.as_array())
        {
            for call in tool_calls {
                if let Some(id) = call.get("id").and_then(|v| v.as_str())
                    && !outputs_after.contains(id)
                {
                    outputs_after.insert(id.to_string());
                    missing_by_index[idx].push(id.to_string());
                }
            }
        }
    }

    let mut normalized = Vec::with_capacity(api_messages.len());
    let mut extra_outputs = 0usize;
    let mut missing_reasoning = 0usize;

    for (idx, mut msg) in api_messages.into_iter().enumerate() {
        let role = msg.get("role").and_then(|v| v.as_str()).unwrap_or("");
        if role == "assistant"
            && allow_reasoning
            && msg.get("tool_calls").and_then(|v| v.as_array()).is_some()
        {
            let needs_reasoning = match msg.get("reasoning_content") {
                Some(value) => value.as_str().map(|s| s.trim().is_empty()).unwrap_or(true),
                None => true,
            };
            if needs_reasoning {
                msg["reasoning_content"] = serde_json::json!(" ");
                missing_reasoning += 1;
            }
        }

        normalized.push(msg);

        if let Some(missing) = missing_by_index.get(idx) {
            for id in missing {
                extra_outputs += 1;
                normalized.push(serde_json::json!({
                    "role": "tool",
                    "tool_call_id": id,
                    "content": missing_output
                }));
            }
        }
    }

    api_messages = normalized;

    if missing_reasoning > 0 {
        jcode_logging::info(&format!(
            "[openrouter] Filled reasoning_content on {} tool-call message(s)",
            missing_reasoning
        ));
    }
    if extra_outputs > 0 {
        jcode_logging::info(&format!(
            "[openrouter] Safety-injected {} missing tool output(s) at request build",
            extra_outputs
        ));
    }

    // Final safety pass: ensure every tool_call_id has at least one tool response after it.
    let mut tool_output_positions: HashMap<String, usize> = HashMap::new();
    for (idx, msg) in api_messages.iter().enumerate() {
        if msg.get("role").and_then(|v| v.as_str()) == Some("tool")
            && let Some(id) = msg.get("tool_call_id").and_then(|v| v.as_str())
        {
            tool_output_positions.entry(id.to_string()).or_insert(idx);
        }
    }

    let mut missing_after: HashSet<String> = HashSet::new();
    for (idx, msg) in api_messages.iter().enumerate() {
        if msg.get("role").and_then(|v| v.as_str()) != Some("assistant") {
            continue;
        }
        if let Some(tool_calls) = msg.get("tool_calls").and_then(|v| v.as_array()) {
            for call in tool_calls {
                if let Some(id) = call.get("id").and_then(|v| v.as_str()) {
                    let has_after = tool_output_positions
                        .get(id)
                        .map(|pos| *pos > idx)
                        .unwrap_or(false);
                    if !has_after {
                        missing_after.insert(id.to_string());
                    }
                }
            }
        }
    }

    if !missing_after.is_empty() {
        for id in missing_after.iter() {
            api_messages.push(serde_json::json!({
                "role": "tool",
                "tool_call_id": id,
                "content": missing_output
            }));
        }
        jcode_logging::info(&format!(
            "[openrouter] Appended {} tool output(s) to satisfy call ordering",
            missing_after.len()
        ));
    }

    // Final pass: ensure tool outputs immediately follow assistant tool calls.
    let mut tool_output_map: HashMap<String, VecDeque<Value>> = HashMap::new();
    let mut missing_tool_outputs: HashMap<String, Value> = HashMap::new();
    for msg in &api_messages {
        if msg.get("role").and_then(|v| v.as_str()) == Some("tool")
            && let Some(id) = msg.get("tool_call_id").and_then(|v| v.as_str())
        {
            let is_missing = msg
                .get("content")
                .and_then(|v| v.as_str())
                .map(|v| v == missing_output)
                .unwrap_or(false);
            if is_missing {
                missing_tool_outputs
                    .entry(id.to_string())
                    .or_insert_with(|| msg.clone());
            } else {
                tool_output_map
                    .entry(id.to_string())
                    .or_default()
                    .push_back(msg.clone());
            }
        }
    }

    let mut reordered: Vec<Value> = Vec::with_capacity(api_messages.len());
    let mut injected_ordered = 0usize;
    let mut dropped_orphans = 0usize;

    for msg in api_messages.into_iter() {
        let role = msg.get("role").and_then(|v| v.as_str()).unwrap_or("");
        if role == "assistant" {
            let tool_calls = msg.get("tool_calls").and_then(|v| v.as_array()).cloned();
            if let Some(tool_calls) = tool_calls {
                if tool_calls.is_empty() {
                    reordered.push(msg);
                    continue;
                }
                reordered.push(msg);
                for call in tool_calls {
                    if let Some(id) = call.get("id").and_then(|v| v.as_str()) {
                        if let Some(tool_msg) = tool_output_map
                            .get_mut(id)
                            .and_then(VecDeque::pop_front)
                            .or_else(|| missing_tool_outputs.get(id).cloned())
                        {
                            reordered.push(tool_msg);
                        } else {
                            injected_ordered += 1;
                            reordered.push(serde_json::json!({
                                "role": "tool",
                                "tool_call_id": id,
                                "content": missing_output
                            }));
                        }
                    }
                }
                continue;
            }
        }

        if role == "tool" {
            dropped_orphans += 1;
            continue;
        }

        reordered.push(msg);
    }

    api_messages = reordered;

    if injected_ordered > 0 {
        jcode_logging::info(&format!(
            "[openrouter] Inserted {} tool output(s) to enforce call ordering",
            injected_ordered
        ));
    }
    if dropped_orphans > 0 {
        jcode_logging::info(&format!(
            "[openrouter] Dropped {} orphaned tool output(s) during re-ordering",
            dropped_orphans
        ));
    }

    api_messages
}

// Purpose: Select and move function outputs beside their calls and convert unmatched real output to user input.
// Invariants: Prefer usable output to missing placeholders and distinguish relocation from duplication in diagnostics.
// Outbound module/file tree:
// crates/jcode-provider-openai/src/request/outputs.rs
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openai/src/request/outputs.rs
// ├── crates/jcode-provider-openai/src/request.rs
// ├── crates/jcode-provider-openai/src/request/tests.rs
// └── crates/jcode-provider-openai/src/request_normalization_tests.rs
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};

pub(super) static REWRITTEN_ORPHAN_TOOL_OUTPUTS: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenAiRequestLogLevel {
    Info,
    Warn,
}

pub(super) fn orphan_tool_output_to_user_message(
    item: &Value,
    missing_output: &str,
) -> Option<Value> {
    let output_value = item.get("output")?;
    let output = if let Some(text) = output_value.as_str() {
        text.trim().to_string()
    } else {
        output_value.to_string()
    };
    if output.is_empty() || output == missing_output {
        return None;
    }

    let call_id = item
        .get("call_id")
        .and_then(|v| v.as_str())
        .unwrap_or("unknown_call");

    Some(serde_json::json!({
        "type": "message",
        "role": "user",
        "content": [{
            "type": "input_text",
            "text": format!("[Recovered orphaned tool output: {}]\n{}", call_id, output)
        }]
    }))
}

pub(super) fn reorder_outputs<F: FnMut(OpenAiRequestLogLevel, &str)>(
    normalized: Vec<Value>,
    missing_output: &str,
    mut logger: F,
) -> Vec<Value> {
    let mut output_map: HashMap<String, usize> = HashMap::new();
    for (index, item) in normalized.iter().enumerate() {
        if item.get("type").and_then(|v| v.as_str()) == Some("function_call_output")
            && let Some(call_id) = item.get("call_id").and_then(|v| v.as_str())
        {
            let is_missing = item
                .get("output")
                .and_then(|v| v.as_str())
                .map(|v| v == missing_output)
                .unwrap_or(false);
            match output_map.get(call_id) {
                Some(existing) => {
                    let existing_missing = normalized[*existing]
                        .get("output")
                        .and_then(|v| v.as_str())
                        .map(|v| v == missing_output)
                        .unwrap_or(false);
                    if existing_missing && !is_missing {
                        output_map.insert(call_id.to_string(), index);
                    }
                }
                None => {
                    output_map.insert(call_id.to_string(), index);
                }
            }
        }
    }

    let mut ordered: Vec<Result<usize, Value>> = Vec::with_capacity(normalized.len());
    let mut used_outputs: HashSet<String> = HashSet::new();
    let mut relocated_outputs: HashSet<String> = HashSet::new();
    let mut injected_ordered = 0usize;
    let mut dropped_duplicate_outputs = 0usize;
    let mut rewritten_orphans = 0usize;
    let mut skipped_empty_orphans = 0usize;

    for (index, item) in normalized.iter().enumerate() {
        let kind = item.get("type").and_then(|v| v.as_str()).unwrap_or("");
        let is_call = matches!(kind, "function_call" | "custom_tool_call");
        if is_call {
            let call_id = item
                .get("call_id")
                .and_then(|v| v.as_str())
                .map(|v| v.to_string());
            ordered.push(Ok(index));
            if let Some(call_id) = call_id {
                if let Some(output_item) = output_map.get(&call_id) {
                    ordered.push(Ok(*output_item));
                    if used_outputs.insert(call_id.clone()) {
                        relocated_outputs.insert(call_id);
                    }
                } else {
                    injected_ordered += 1;
                    ordered.push(Err(serde_json::json!({
                        "type": "function_call_output",
                        "call_id": call_id,
                        "output": missing_output
                    })));
                    used_outputs.insert(call_id);
                }
            }
            continue;
        }

        if kind == "function_call_output" {
            if let Some(call_id) = item.get("call_id").and_then(|v| v.as_str())
                && used_outputs.contains(call_id)
            {
                // The first original was already emitted next to its call.
                // Only additional originals are actual duplicate outputs.
                if !relocated_outputs.remove(call_id) {
                    dropped_duplicate_outputs += 1;
                }
                continue;
            }
            if let Some(message_item) = orphan_tool_output_to_user_message(item, missing_output) {
                ordered.push(Err(message_item));
                rewritten_orphans += 1;
            } else {
                skipped_empty_orphans += 1;
            }
            continue;
        }

        ordered.push(Ok(index));
    }

    if injected_ordered > 0 {
        logger(
            OpenAiRequestLogLevel::Info,
            &format!(
                "[openai] Inserted {} tool output(s) to enforce call ordering",
                injected_ordered
            ),
        );
    }
    if dropped_duplicate_outputs > 0 {
        logger(
            OpenAiRequestLogLevel::Info,
            &format!(
                "[openai] Dropped {} duplicate tool output(s) during re-ordering",
                dropped_duplicate_outputs
            ),
        );
    }
    if rewritten_orphans > 0 {
        let total = REWRITTEN_ORPHAN_TOOL_OUTPUTS
            .fetch_add(rewritten_orphans as u64, Ordering::Relaxed)
            + rewritten_orphans as u64;
        logger(
            OpenAiRequestLogLevel::Info,
            &format!(
                "[openai] Rewrote {} orphaned tool output(s) as user messages (total={})",
                rewritten_orphans, total
            ),
        );
    }
    if skipped_empty_orphans > 0 {
        logger(
            OpenAiRequestLogLevel::Info,
            &format!(
                "[openai] Skipped {} empty orphaned tool output(s) during re-ordering",
                skipped_empty_orphans
            ),
        );
    }

    // Count actual wire emissions first. Only repeated calls sharing a selected
    // output require a clone. The final emission moves its entire Value subtree.
    let mut remaining = vec![0usize; normalized.len()];
    for index in ordered.iter().flatten() {
        remaining[*index] += 1;
    }
    let mut normalized = normalized;
    ordered
        .into_iter()
        .map(|entry| match entry {
            Err(item) => item,
            Ok(index) => {
                remaining[index] -= 1;
                if remaining[index] == 0 {
                    normalized[index].take()
                } else {
                    normalized[index].clone()
                }
            }
        })
        .collect()
}

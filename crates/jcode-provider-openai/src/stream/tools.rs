// Purpose: Correlate item, call and output-index identities and incrementally emit tool arguments.
// Invariants: Keep emitted IDs stable, append only unseen suffixes and reject snapshots inconsistent with emitted bytes.
// Outbound module/file tree:
// crates/jcode-provider-openai/src/stream/tools.rs
// ├── crates/jcode-logging/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openai/src/stream/tools.rs
// ├── crates/jcode-provider-openai/src/stream.rs
// ├── crates/jcode-provider-openai/src/stream/events.rs
// └── crates/jcode-provider-openai/src/stream/output.rs
use jcode_message_types::{StreamEvent, sanitize_tool_id};
use serde_json::Value;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};

static FALLBACK_TOOL_CALL_COUNTER: AtomicU64 = AtomicU64::new(1);
static NORMALIZED_NULL_TOOL_ARGUMENTS: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Default)]
pub struct StreamingToolCallState {
    identities: HashSet<String>,
    fallback_id: String,
    pub(super) call_id: Option<String>,
    pub(super) name: Option<String>,
    pub(super) arguments: String,
    emitted_id: Option<String>,
    started: bool,
    emitted_arguments: usize,
    complete: bool,
    order: usize,
}

pub(super) fn normalize_openai_tool_arguments(raw_arguments: String) -> String {
    let trimmed = raw_arguments.trim();
    if trimmed.is_empty() || trimmed == "null" {
        let total = NORMALIZED_NULL_TOOL_ARGUMENTS.fetch_add(1, Ordering::Relaxed) + 1;
        jcode_logging::warn(&format!(
            "[openai] Normalized empty/null tool arguments to empty object (total={})",
            total
        ));
        "{}".to_string()
    } else {
        raw_arguments
    }
}

pub(super) fn streaming_tool_item_id(item: &Value) -> Option<String> {
    item.get("id")
        .and_then(|v| v.as_str())
        .filter(|id| !id.trim().is_empty())
        .or_else(|| {
            item.get("item_id")
                .and_then(|v| v.as_str())
                .filter(|id| !id.trim().is_empty())
        })
        .map(|id| id.to_string())
}

pub(super) fn tool_call_state<'a>(
    calls: &'a mut HashMap<String, StreamingToolCallState>,
    completed: &mut HashSet<String>,
    output_index: Option<u64>,
    item_id: Option<&str>,
    call_id: Option<&str>,
) -> Option<&'a mut StreamingToolCallState> {
    let item_id = item_id.filter(|id| !id.trim().is_empty());
    let call_id = call_id.filter(|id| !id.trim().is_empty());
    // Some Responses-compatible providers regenerate item IDs on every event.
    // output_index is stable even on argument deltas without a call_id. Keep
    // aliases so item-only/call-only snapshots still find the same call.
    // Keep raw item IDs for callers of the public parser's completed-item set,
    // and namespace synthetic identities away from ordinary provider IDs.
    let identities: Vec<String> = output_index
        .map(|index| format!("\0output:{index}"))
        .into_iter()
        .chain(item_id.map(str::to_string))
        .chain(call_id.map(|id| format!("\0call:{id}")))
        .collect();
    if identities.iter().any(|id| completed.contains(id)) {
        completed.extend(identities);
        return None;
    }
    let key = identities
        .iter()
        .find_map(|identity| {
            calls
                .iter()
                .find_map(|(key, state)| state.identities.contains(identity).then(|| key.clone()))
        })
        .or_else(|| identities.first().cloned())?;
    let order = calls.values().map(|state| state.order).max().unwrap_or(0) + 1;
    let state = calls.entry(key).or_insert_with(|| StreamingToolCallState {
        order,
        fallback_id: item_id.or(call_id).map(str::to_string).unwrap_or_else(|| {
            format!(
                "fallback_call_{}",
                FALLBACK_TOOL_CALL_COUNTER.fetch_add(1, Ordering::Relaxed)
            )
        }),
        ..Default::default()
    });
    state.identities.extend(identities);
    Some(state)
}

pub(super) fn update_tool_call_from_item(
    state: &mut StreamingToolCallState,
    item: &Value,
    complete: bool,
) -> bool {
    if let Some(id) = item
        .get("call_id")
        .and_then(Value::as_str)
        .filter(|id| !id.trim().is_empty())
    {
        state.call_id = Some(id.to_string());
    }
    if let Some(name) = item.get("name").and_then(Value::as_str) {
        state.name = Some(name.to_string());
    }
    let arguments = item
        .get("arguments")
        .or_else(|| item.get("input"))
        .map(|value| {
            value
                .as_str()
                .map(str::to_string)
                .unwrap_or_else(|| value.to_string())
        });
    if complete {
        complete_tool_arguments(state, arguments)
    } else {
        if state.arguments.is_empty()
            && let Some(arguments) = arguments
        {
            state.arguments = arguments;
        }
        true
    }
}

pub(super) fn inconsistent_tool_arguments() -> Option<StreamEvent> {
    Some(StreamEvent::Error {
        message: "OpenAI tool argument snapshot differs from streamed arguments".to_string(),
        retry_after_secs: None,
    })
}

pub(super) fn stream_tool_calls(
    calls: &mut HashMap<String, StreamingToolCallState>,
    completed: &mut HashSet<String>,
    pending: &mut VecDeque<StreamEvent>,
) -> Option<StreamEvent> {
    // Keyed events let every named call advance independently, even when an
    // earlier call has not supplied any arguments yet.
    let mut ready: Vec<_> = calls
        .iter()
        .filter(|(_, state)| {
            state.started || state.name.as_ref().is_some_and(|name| !name.is_empty())
        })
        .map(|(id, state)| (state.order, id.clone()))
        .collect();
    ready.sort_by_key(|(order, _)| *order);
    for (_, item_id) in ready {
        let std::collections::hash_map::Entry::Occupied(mut entry) = calls.entry(item_id) else {
            continue;
        };
        let state = entry.get_mut();
        let id = state
            .emitted_id
            .get_or_insert_with(|| {
                sanitize_tool_id(
                    state
                        .call_id
                        .as_deref()
                        .filter(|id| !id.trim().is_empty())
                        .unwrap_or(&state.fallback_id),
                )
            })
            .clone();
        if !state.started {
            let Some(name) = state.name.clone() else {
                continue;
            };
            pending.push_back(StreamEvent::ToolUseStart {
                id: id.clone(),
                name,
            });
            state.started = true;
        }
        if state.complete {
            state.arguments = normalize_openai_tool_arguments(std::mem::take(&mut state.arguments));
        }
        // Hold only a possible empty/null value until it can be normalized.
        // Ordinary JSON fragments flow through without waiting for valid JSON.
        if state.complete || !"null".starts_with(state.arguments.trim()) {
            let delta = &state.arguments[state.emitted_arguments..];
            if !delta.is_empty() {
                pending.push_back(StreamEvent::ToolInputDeltaFor {
                    id: id.clone(),
                    delta: delta.to_string(),
                });
                state.emitted_arguments = state.arguments.len();
            }
        }
        if !state.complete {
            continue;
        }
        pending.push_back(StreamEvent::ToolUseEndFor { id });
        completed.extend(entry.remove().identities);
    }
    pending.pop_front()
}

pub(super) fn complete_tool_arguments(
    state: &mut StreamingToolCallState,
    arguments: Option<String>,
) -> bool {
    if let Some(arguments) = arguments {
        // A done snapshot normally repeats the deltas. Only its unseen suffix
        // may be appended, otherwise the consumer would parse duplicated JSON.
        if !arguments.starts_with(&state.arguments[..state.emitted_arguments]) {
            return false;
        }
        state.arguments = arguments;
    }
    state.complete = true;
    true
}

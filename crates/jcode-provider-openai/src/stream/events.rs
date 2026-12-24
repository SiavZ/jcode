// Purpose: Translate one Responses event into agent stream events for the shared HTTP and WebSocket parser.
// Invariants: Report actual model changes before dependent events and separate transport notices from structured content.
// Outbound module/file tree:
// crates/jcode-provider-openai/src/stream/events.rs
// ├── crates/jcode-logging/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-message-types/src/provider_native.rs
// ├── crates/jcode-provider-core/src/recovery.rs
// ├── crates/jcode-provider-openai/src/stream.rs
// ├── crates/jcode-provider-openai/src/stream/metadata.rs
// ├── crates/jcode-provider-openai/src/stream/output.rs
// ├── crates/jcode-provider-openai/src/stream/tools.rs
// ├── crates/jcode-provider-openai/src/stream_text.rs
// ├── crates/jcode-provider-openai/src/websocket_health.rs
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openai/src/stream/events.rs
// └── crates/jcode-provider-openai/src/stream.rs
use super::metadata::{
    cache_response_evidence, extract_error_with_retry, extract_service_tier,
    extract_stop_reason_from_response, extract_usage_from_response,
};
use super::tools::{
    complete_tool_arguments, inconsistent_tool_arguments, stream_tool_calls,
    streaming_tool_item_id, tool_call_state, update_tool_call_from_item,
};
use super::{
    EventMetadata, ResponseSseEvent, ResponseText, StreamingToolCallState,
    handle_openai_output_item,
};
use crate::websocket_health::{is_structured_response_event, is_websocket_fallback_notice};
use jcode_message_types::StreamEvent;
use serde_json::Value;
use std::collections::{HashMap, HashSet, VecDeque};

pub(super) fn parse_event(
    data: &str,
    response_text: &mut ResponseText,
    saw_thinking_delta: &mut bool,
    streaming_tool_calls: &mut HashMap<String, StreamingToolCallState>,
    completed_tool_items: &mut HashSet<String>,
    pending: &mut VecDeque<StreamEvent>,
    metadata: &mut EventMetadata,
) -> Option<StreamEvent> {
    // Use only upstream response metadata, never the requested model alias.
    // Keep this in the shared parser so WebSocket and HTTP transports agree.
    let mut event = parse_openai_response_event_inner(
        data,
        response_text,
        saw_thinking_delta,
        streaming_tool_calls,
        completed_tool_items,
        pending,
        metadata,
    );
    if let Some(model) = metadata.model.take() {
        if let Some(event) = event {
            pending.push_front(event);
        }
        event = Some(StreamEvent::ResolvedModel { model });
    }
    if !metadata.before.is_empty() {
        if let Some(event) = event {
            pending.push_front(event);
        }
        while let Some(prior) = metadata.before.pop_back() {
            pending.push_front(prior);
        }
        return pending.pop_front();
    }
    event
}

fn parse_openai_response_event_inner(
    data: &str,
    response_text: &mut ResponseText,
    saw_thinking_delta: &mut bool,
    streaming_tool_calls: &mut HashMap<String, StreamingToolCallState>,
    completed_tool_items: &mut HashSet<String>,
    pending: &mut VecDeque<StreamEvent>,
    metadata: &mut EventMetadata,
) -> Option<StreamEvent> {
    if data == "[DONE]" {
        response_text.finish(None, pending);
        pending.push_back(StreamEvent::MessageEnd { stop_reason: None });
        return pending.pop_front();
    }

    if is_websocket_fallback_notice(data) {
        if let Some(stop) = jcode_provider_core::recovery::error_body_stop(data) {
            return Some(StreamEvent::Error {
                message: stop.marker().into(),
                retry_after_secs: None,
            });
        }
        jcode_logging::warn("OpenAI stream transport notice (body omitted)");
        return None;
    }

    if data
        .to_lowercase()
        .contains("stream disconnected before completion")
        && !is_structured_response_event(data)
    {
        return Some(StreamEvent::Error {
            message: data.to_string(),
            retry_after_secs: None,
        });
    }

    let mut event: ResponseSseEvent = match serde_json::from_str(data) {
        Ok(parsed) => parsed,
        Err(error) => {
            jcode_logging::warn(&format!(
                "OpenAI SSE JSON parse failed: {} (payload omitted)",
                error
            ));
            return None;
        }
    };

    metadata.model = event
        .response
        .as_ref()
        .and_then(|response| response.get("model"))
        .and_then(Value::as_str)
        .filter(|model| !model.trim().is_empty())
        .map(str::to_owned);

    if matches!(
        event.kind.as_str(),
        "response.completed" | "response.incomplete"
    ) && let Some(response) = event.response.as_ref()
    {
        jcode_logging::info(&format!(
            "OPENAI_CACHE_RESPONSE: {}",
            cache_response_evidence(response)
        ));
    }

    match event.kind.as_str() {
        "response.completed" | "response.incomplete" => {
            response_text.finish(event.response.as_ref(), pending)
        }
        "response.output_text.annotation.added"
        | "response.output_text.done"
        | "response.content_part.done" => {
            response_text.metadata(event);
            return None;
        }
        "response.in_progress" | "rate_limits.updated" => {}
        _ if !response_text.boundary.is_empty() => response_text.finish(None, &mut metadata.before),
        _ => {}
    }

    if let Some(items) = metadata.output.as_mut() {
        match event.kind.as_str() {
            "response.output_item.done" => items.extend(event.item.iter().cloned()),
            "response.completed" => {
                metadata.completed = true;
                // Prefer the authoritative output. Some compatible endpoints
                // only expose the completed items in the preceding SSE frames.
                if let Some(Value::Array(output)) =
                    event.response.as_mut().and_then(|r| r.get_mut("output"))
                    && !output.is_empty()
                {
                    *items = std::mem::take(output);
                }
            }
            _ => {}
        }
    }

    match event.kind.as_str() {
        "response.created" => {
            return event.response.as_ref().and_then(extract_service_tier);
        }
        "response.output_text.delta" => return response_text.delta(event),
        "response.reasoning_summary_part.added" => {
            // Each summary part is a separate paragraph, not another token
            // chunk. Preserve its boundary just as the item.done fallback's
            // summary.join("\n") does, without splitting ordinary deltas or
            // adding a leading blank line before the first part.
            if event.summary_index.is_some_and(|index| index > 0) && *saw_thinking_delta {
                return Some(StreamEvent::ThinkingDelta("\n".to_string()));
            }
        }
        "response.reasoning.delta" | "response.reasoning_summary_text.delta" => {
            if let Some(delta) = event.delta {
                *saw_thinking_delta = true;
                return Some(StreamEvent::ThinkingDelta(delta));
            }
        }
        "response.reasoning.done" | "response.output_item.added" => {
            if let Some(item) = &event.item {
                if item.get("type").and_then(Value::as_str) == Some("web_search_call") {
                    return Some(StreamEvent::ProviderNative {
                        provider: jcode_message_types::provider_native::PROVIDER_NATIVE_OPENAI
                            .to_string(),
                        item: item.clone(),
                    });
                }
                if item.get("type").and_then(|v| v.as_str()) == Some("reasoning") {
                    return Some(StreamEvent::ThinkingStart);
                }
                if matches!(
                    item.get("type").and_then(|v| v.as_str()),
                    Some("function_call") | Some("custom_tool_call")
                ) {
                    let state = tool_call_state(
                        streaming_tool_calls,
                        completed_tool_items,
                        event.output_index,
                        streaming_tool_item_id(item).as_deref(),
                        item.get("call_id").and_then(Value::as_str),
                    )?;
                    update_tool_call_from_item(state, item, false);
                    return stream_tool_calls(streaming_tool_calls, completed_tool_items, pending);
                }
            }
        }
        "response.function_call_arguments.delta" | "response.custom_tool_call_input.delta" => {
            let state = tool_call_state(
                streaming_tool_calls,
                completed_tool_items,
                event.output_index,
                event.item_id.as_deref(),
                event.call_id.as_deref(),
            )?;
            if let Some(call_id) = event.call_id.filter(|id| !id.trim().is_empty()) {
                state.call_id = Some(call_id);
            }
            if let Some(name) = event.name {
                state.name = Some(name);
            }
            if let Some(delta) = event.delta {
                state.arguments.push_str(&delta);
            }
            return stream_tool_calls(streaming_tool_calls, completed_tool_items, pending);
        }
        "response.function_call_arguments.done" | "response.custom_tool_call_input.done" => {
            let state = tool_call_state(
                streaming_tool_calls,
                completed_tool_items,
                event.output_index,
                event.item_id.as_deref(),
                event.call_id.as_deref(),
            )?;
            if let Some(call_id) = event.call_id.filter(|id| !id.trim().is_empty()) {
                state.call_id = Some(call_id);
            }
            if let Some(name) = event.name {
                state.name = Some(name);
            }
            if !complete_tool_arguments(state, event.arguments.or(event.input)) {
                return inconsistent_tool_arguments();
            }
            return stream_tool_calls(streaming_tool_calls, completed_tool_items, pending);
        }
        "response.output_item.done" => {
            if let Some(item) = event.item {
                use jcode_message_types::provider_native::{
                    OPENAI_MESSAGE_PHASE, PROVIDER_NATIVE_OPENAI, is_openai_timing_item,
                };
                if metadata.persistent && is_openai_timing_item(&item) {
                    return Some(StreamEvent::ProviderNative {
                        provider: PROVIDER_NATIVE_OPENAI.into(),
                        item,
                    });
                }
                if matches!(
                    item.get("type").and_then(|v| v.as_str()),
                    Some("function_call") | Some("custom_tool_call")
                ) && (event.output_index.is_some()
                    || streaming_tool_item_id(&item).is_some()
                    || item
                        .get("call_id")
                        .and_then(Value::as_str)
                        .is_some_and(|id| !id.trim().is_empty()))
                {
                    let state = tool_call_state(
                        streaming_tool_calls,
                        completed_tool_items,
                        event.output_index,
                        streaming_tool_item_id(&item).as_deref(),
                        item.get("call_id").and_then(Value::as_str),
                    )?;
                    if !update_tool_call_from_item(state, &item, true) {
                        return inconsistent_tool_arguments();
                    }
                    return stream_tool_calls(streaming_tool_calls, completed_tool_items, pending);
                }
                let is_message = item.get("type").and_then(Value::as_str) == Some("message");
                let phase = if metadata.persistent && is_message {
                    item["phase"]
                        .as_str()
                        .filter(|p| matches!(*p, "commentary" | "final_answer"))
                        .map(str::to_owned)
                } else {
                    None
                };
                let first =
                    handle_openai_output_item(item, response_text, saw_thinking_delta, pending);
                if is_message {
                    // Some endpoints only supply URLs on response.completed.
                    // Keep the citation frame open for that snapshot, but do
                    // not delay ordinary messages or their streamed text.
                    let boundary = if response_text.has_markers() {
                        &mut response_text.boundary
                    } else {
                        &mut *pending
                    };
                    // Follow the text (including late citation corrections) with
                    // its phase without saving a second copy of the answer.
                    if let Some(phase) = phase {
                        boundary.push_back(StreamEvent::ProviderNative {
                            provider: PROVIDER_NATIVE_OPENAI.into(),
                            item: serde_json::json!({"type":OPENAI_MESSAGE_PHASE, "phase":phase}),
                        });
                    }
                    // output_item.done, not reasoning or response.completed, is
                    // the actual assistant-message boundary. Preserve fallback
                    // text before the marker and reset deduplication per message.
                    boundary.push_back(StreamEvent::TextDone);
                }
                return first.or_else(|| pending.pop_front());
            }
        }
        "response.incomplete" => {
            if let Some(tier) = event.response.as_ref().and_then(extract_service_tier) {
                pending.push_back(tier);
            }
            let stop_reason = event
                .response
                .as_ref()
                .and_then(|response| extract_stop_reason_from_response(response, false))
                .or_else(|| Some("incomplete".to_string()));
            if let Some(response) = event.response
                && let Some(usage_event) = extract_usage_from_response(&response)
            {
                pending.push_back(usage_event);
            }
            pending.push_back(StreamEvent::MessageEnd { stop_reason });
            return pending.pop_front();
        }
        "response.completed" => {
            if let Some(tier) = event.response.as_ref().and_then(extract_service_tier) {
                pending.push_back(tier);
            }
            // A progress message can precede a tool call in the same response.
            // Marking that batch as truncated discards its calls and forces a
            // full replay instead of answering them on the warm WebSocket.
            let tools_complete =
                !completed_tool_items.is_empty() && streaming_tool_calls.is_empty();
            let stop_reason = event
                .response
                .as_ref()
                .and_then(|response| extract_stop_reason_from_response(response, tools_complete));
            if let Some(response) = event.response
                && let Some(usage_event) = extract_usage_from_response(&response)
            {
                pending.push_back(usage_event);
            }
            pending.push_back(StreamEvent::MessageEnd { stop_reason });
            return pending.pop_front();
        }
        "response.failed" | "response.error" | "error" => {
            jcode_logging::warn(&format!(
                "OpenAI stream error event (type={}, body omitted)",
                event.kind
            ));
            // Decode uncommon error frames in full without allocating for
            // arbitrary extra fields on every token or tool-argument delta.
            let (message, retry_after_secs) = match serde_json::from_str(data) {
                Ok(frame) => extract_error_with_retry(&frame),
                // The typed event may have skipped an invalid diagnostic
                // field. An error still ends the stream, never silently drop it.
                Err(_) => {
                    let message = jcode_provider_core::recovery::turn_stop(data)
                        .map_or("OpenAI stream returned an invalid error envelope", |stop| {
                            stop.marker()
                        });
                    (message.to_owned(), None)
                }
            };
            return Some(StreamEvent::Error {
                message,
                retry_after_secs,
            });
        }
        _ => {}
    }

    None
}

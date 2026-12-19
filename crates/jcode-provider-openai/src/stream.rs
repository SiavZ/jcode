// Purpose: Buffer HTTP bytes and dispatch Responses events through the shared HTTP and WebSocket parser.
// Invariants: Keep split UTF-8 intact, report actual model changes before dependent events and separate transport notices from structured content.
// Outbound module/file tree:
// crates/jcode-provider-openai/src/stream.rs
// ├── crates/jcode-core/src/util.rs
// ├── crates/jcode-logging/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-message-types/src/provider_native.rs
// ├── crates/jcode-provider-openai/src/resolved_model_tests.rs
// ├── crates/jcode-provider-openai/src/stream/metadata.rs
// ├── crates/jcode-provider-openai/src/stream/output.rs
// ├── crates/jcode-provider-openai/src/stream/tools.rs
// ├── crates/jcode-provider-openai/src/stream_benchmarks.rs
// ├── crates/jcode-provider-openai/src/stream_citation_tests.rs
// ├── crates/jcode-provider-openai/src/stream_tests.rs
// ├── crates/jcode-provider-openai/src/stream_tool_tests.rs
// ├── crates/jcode-provider-openai/src/text_framing_tests.rs
// ├── crates/jcode-provider-openai/src/websocket_health.rs
// ├── external: anyhow [runtime]
// ├── external: bytes [runtime]
// ├── external: futures [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openai/src/stream.rs
// ├── crates/jcode-provider-copilot-runtime/src/transport.rs
// ├── crates/jcode-provider-openai-runtime/src/native_compaction.rs
// ├── crates/jcode-provider-openai-runtime/src/openai/stream.rs
// ├── crates/jcode-provider-openai/src/lib.rs
// ├── crates/jcode-provider-openai/src/resolved_model_tests.rs
// ├── crates/jcode-provider-openai/src/stream_benchmarks.rs
// ├── crates/jcode-provider-openai/src/stream_citation_tests.rs
// ├── crates/jcode-provider-openai/src/stream_tests.rs
// ├── crates/jcode-provider-openai/src/stream_tests/usage.rs
// ├── crates/jcode-provider-openai/src/stream_tool_tests.rs
// ├── crates/jcode-provider-openai/src/stream_tool_tests/identity.rs
// ├── crates/jcode-provider-openai/src/text_framing_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_sse_stream.rs
// └── crates/jcode-tui/src/tui/app/compaction_notice_tests.rs
use crate::websocket_health::{is_structured_response_event, is_websocket_fallback_notice};
use anyhow::Result;
use bytes::Bytes;
use futures::Stream;
use jcode_message_types::StreamEvent;
use serde::Deserialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet, VecDeque};
use std::pin::Pin;
use std::task::{Context as TaskContext, Poll};

mod metadata;
mod output;
mod tools;

pub use metadata::extract_usage_from_response;
use metadata::*;
pub use output::handle_openai_output_item;
pub use tools::StreamingToolCallState;
use tools::*;

#[derive(Deserialize, Debug)]
struct ResponseSseEvent {
    #[serde(rename = "type")]
    kind: String,
    item: Option<Value>,
    delta: Option<String>,
    item_id: Option<String>,
    output_index: Option<u64>,
    summary_index: Option<u64>,
    call_id: Option<String>,
    name: Option<String>,
    arguments: Option<String>,
    input: Option<String>,
    response: Option<Value>,
    error: Option<Value>,
}

pub fn parse_openai_response_event(
    data: &str,
    saw_text_delta: &mut bool,
    saw_thinking_delta: &mut bool,
    streaming_tool_calls: &mut HashMap<String, StreamingToolCallState>,
    completed_tool_items: &mut HashSet<String>,
    pending: &mut VecDeque<StreamEvent>,
) -> Option<StreamEvent> {
    // Use only upstream response metadata, never the requested model alias.
    // Keep this in the shared parser so WebSocket and HTTP transports agree.
    let mut model = None;
    let event = parse_openai_response_event_inner(
        data,
        saw_text_delta,
        saw_thinking_delta,
        streaming_tool_calls,
        completed_tool_items,
        pending,
        &mut model,
    );
    if let Some(model) = model {
        if let Some(event) = event {
            pending.push_front(event);
        }
        return Some(StreamEvent::ResolvedModel { model });
    }
    event
}

fn parse_openai_response_event_inner(
    data: &str,
    saw_text_delta: &mut bool,
    saw_thinking_delta: &mut bool,
    streaming_tool_calls: &mut HashMap<String, StreamingToolCallState>,
    completed_tool_items: &mut HashSet<String>,
    pending: &mut VecDeque<StreamEvent>,
    resolved_model: &mut Option<String>,
) -> Option<StreamEvent> {
    if data == "[DONE]" {
        return Some(StreamEvent::MessageEnd { stop_reason: None });
    }

    if is_websocket_fallback_notice(data) {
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

    let event: ResponseSseEvent = match serde_json::from_str(data) {
        Ok(parsed) => parsed,
        Err(error) => {
            jcode_logging::warn(&format!(
                "OpenAI SSE JSON parse failed: {} (payload omitted)",
                error
            ));
            return None;
        }
    };

    *resolved_model = event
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
        "response.created" => {
            return event.response.as_ref().and_then(extract_service_tier);
        }
        "response.output_text.delta" => {
            if let Some(delta) = event.delta {
                *saw_text_delta = true;
                // Text is data, even when it quotes a tool-call example. Only
                // structured function/custom-tool events may start a tool call.
                return (!delta.is_empty()).then_some(StreamEvent::TextDelta(delta));
            }
        }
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
                let first =
                    handle_openai_output_item(item, saw_text_delta, saw_thinking_delta, pending);
                if is_message {
                    // output_item.done, not reasoning or response.completed, is
                    // the actual assistant-message boundary. Preserve fallback
                    // text before the marker and reset deduplication per message.
                    pending.push_back(StreamEvent::TextDone);
                    *saw_text_delta = false;
                }
                return first.or_else(|| pending.pop_front());
            }
        }
        "response.incomplete" => {
            let stop_reason = event
                .response
                .as_ref()
                .and_then(extract_stop_reason_from_response)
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
            let stop_reason = event
                .response
                .as_ref()
                .and_then(extract_stop_reason_from_response);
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
            let (message, retry_after_secs) =
                extract_error_with_retry(&event.response, &event.error);
            return Some(StreamEvent::Error {
                message,
                retry_after_secs,
            });
        }
        _ => {}
    }

    None
}

pub struct OpenAIResponsesStream {
    last_transport_activity: std::time::Instant,
    transport_bytes: u64,
    inner: Pin<Box<dyn Stream<Item = Result<Bytes, reqwest::Error>> + Send>>,
    buffer: String,
    /// Carries incomplete multi-byte UTF-8 sequences across chunk boundaries
    /// so split CJK characters are not dropped (#609).
    utf8: jcode_core::util::Utf8StreamDecoder,
    pending: VecDeque<StreamEvent>,
    resolved_model: Option<String>,
    saw_text_delta: bool,
    saw_thinking_delta: bool,
    streaming_tool_calls: HashMap<String, StreamingToolCallState>,
    completed_tool_items: HashSet<String>,
}

impl OpenAIResponsesStream {
    pub fn new(stream: impl Stream<Item = Result<Bytes, reqwest::Error>> + Send + 'static) -> Self {
        Self {
            last_transport_activity: std::time::Instant::now(),
            transport_bytes: 0,
            inner: Box::pin(stream),
            buffer: String::new(),
            utf8: jcode_core::util::Utf8StreamDecoder::new(),
            pending: VecDeque::new(),
            resolved_model: None,
            saw_text_delta: false,
            saw_thinking_delta: false,
            streaming_tool_calls: HashMap::new(),
            completed_tool_items: HashSet::new(),
        }
    }

    /// Includes SSE comments and status events that do not produce agent events.
    pub fn transport_idle_for(&self) -> std::time::Duration {
        self.last_transport_activity.elapsed()
    }

    pub fn transport_bytes(&self) -> u64 {
        self.transport_bytes
    }

    fn parse_next_event(&mut self) -> Option<StreamEvent> {
        if let Some(event) = self.pending.pop_front() {
            return Some(event);
        }

        while let Some(pos) = self.buffer.find("\n\n") {
            let event_str = self.buffer[..pos].to_string();
            self.buffer = self.buffer[pos + 2..].to_string();

            let mut data_lines = Vec::new();
            for line in event_str.lines() {
                if let Some(data) = jcode_core::util::sse_data_line(line) {
                    data_lines.push(data);
                }
            }

            if data_lines.is_empty() {
                continue;
            }

            let data = data_lines.join("\n");
            if let Some(event) = parse_openai_response_event(
                &data,
                &mut self.saw_text_delta,
                &mut self.saw_thinking_delta,
                &mut self.streaming_tool_calls,
                &mut self.completed_tool_items,
                &mut self.pending,
            ) {
                return Some(event);
            }
        }

        None
    }
}

impl Stream for OpenAIResponsesStream {
    type Item = Result<StreamEvent>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<Option<Self::Item>> {
        loop {
            if let Some(event) = self.parse_next_event() {
                if let StreamEvent::ResolvedModel { model } = &event {
                    if self.resolved_model.as_ref() == Some(model) {
                        continue;
                    }
                    self.resolved_model = Some(model.clone());
                }
                return Poll::Ready(Some(Ok(event)));
            }

            match self.inner.as_mut().poll_next(cx) {
                Poll::Ready(Some(Ok(bytes))) => {
                    if !bytes.is_empty() {
                        self.last_transport_activity = std::time::Instant::now();
                        self.transport_bytes += bytes.len() as u64;
                    }
                    let text = self.utf8.decode(&bytes);
                    self.buffer.push_str(&text);
                }
                Poll::Ready(Some(Err(e))) => {
                    return Poll::Ready(Some(Err(anyhow::Error::new(e).context("Stream error"))));
                }
                Poll::Ready(None) => {
                    return Poll::Ready(None);
                }
                Poll::Pending => {
                    return Poll::Pending;
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "stream_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "stream_benchmarks.rs"]
mod benchmarks;

#[cfg(test)]
#[path = "resolved_model_tests.rs"]
mod resolved_model_tests;

#[cfg(test)]
#[path = "stream_tool_tests.rs"]
mod stream_tool_tests;

#[cfg(test)]
#[path = "stream_citation_tests.rs"]
mod stream_citation_tests;

#[cfg(test)]
#[path = "text_framing_tests.rs"]
mod text_framing_tests;

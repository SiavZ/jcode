// Purpose: Decode streamed Responses frames into reasoning, text, tool and usage events.
// Invariants: Buffer partial UTF-8 frames and emit queued events in order before ending the stream.
// Outbound module/file tree:
// crates/jcode-provider-openrouter-runtime/src/opencode_go_responses.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/opencode_go_responses/tests.rs
// ├── external: anyhow [runtime]
// ├── external: bytes [runtime]
// ├── external: futures [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openrouter-runtime/src/opencode_go_responses.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/opencode_go_responses/tests.rs
// └── crates/jcode-provider-openrouter-runtime/src/openrouter_sse_stream/attempt.rs
//! OpenCode Go's model-specific OpenAI Responses API adapter.
//!
//! OpenCode Go exposes a small set of models through `/responses` while the
//! remaining catalog continues to use `/chat/completions`.  Keep this adapter
//! local to the OpenRouter-compatible runtime so the protocol choice is made
//! from the configured OpenCode Go profile without changing other providers.

use bytes::Bytes;
use futures::Stream;
use jcode_message_types::{StreamEvent, sanitize_tool_id};
use serde_json::Value;
use std::collections::HashMap;
use std::pin::Pin;
use std::task::{Context, Poll};

#[derive(Default)]
struct ToolState {
    call_id: String,
    name: String,
    arguments: String,
}

pub(crate) struct ResponsesStream {
    inner: Pin<Box<dyn Stream<Item = Result<Bytes, reqwest::Error>> + Send>>,
    // Retain raw bytes until a complete SSE frame arrives: transport chunks
    // can split a UTF-8 character at any byte.
    buffer: Vec<u8>,
    pending: Vec<StreamEvent>,
    resolved_model: Option<String>,
    tools: HashMap<String, ToolState>,
    thinking: bool,
    ended: bool,
}

impl ResponsesStream {
    pub(crate) fn new(
        stream: impl Stream<Item = Result<Bytes, reqwest::Error>> + Send + 'static,
    ) -> Self {
        Self {
            inner: Box::pin(stream),
            buffer: Vec::new(),
            pending: Vec::new(),
            resolved_model: None,
            tools: HashMap::new(),
            thinking: false,
            ended: false,
        }
    }

    fn parse_event(&mut self, data: &str) {
        let Ok(value) = serde_json::from_str::<Value>(data) else {
            return;
        };
        if let Some(model) = value
            .get("response")
            .and_then(|response| response.get("model"))
            .and_then(Value::as_str)
            .filter(|model| !model.trim().is_empty())
            && self.resolved_model.as_deref() != Some(model)
        {
            self.resolved_model = Some(model.to_owned());
            self.pending.push(StreamEvent::ResolvedModel {
                model: model.to_owned(),
            });
        }
        let kind = value
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default();
        match kind {
            "response.output_text.delta" => {
                if self.thinking {
                    self.pending.push(StreamEvent::ThinkingEnd);
                    self.thinking = false;
                }
                if let Some(delta) = value.get("delta").and_then(Value::as_str) {
                    self.pending.push(StreamEvent::TextDelta(delta.to_string()));
                }
            }
            "response.reasoning.delta" | "response.reasoning_summary_text.delta" => {
                if !self.thinking {
                    self.pending.push(StreamEvent::ThinkingStart);
                    self.thinking = true;
                }
                if let Some(delta) = value.get("delta").and_then(Value::as_str) {
                    self.pending
                        .push(StreamEvent::ThinkingDelta(delta.to_string()));
                }
            }
            "response.output_item.added" => {
                if let Some(item) = value.get("item")
                    && item.get("type").and_then(Value::as_str) == Some("reasoning")
                    && !self.thinking
                {
                    self.pending.push(StreamEvent::ThinkingStart);
                    self.thinking = true;
                } else if let Some(item) = value.get("item")
                    && item.get("type").and_then(Value::as_str) == Some("function_call")
                    && let Some(item_id) = item.get("id").and_then(Value::as_str)
                {
                    let state = self.tools.entry(item_id.to_string()).or_default();
                    state.call_id = item
                        .get("call_id")
                        .and_then(Value::as_str)
                        .unwrap_or(item_id)
                        .to_string();
                    state.name = item
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    if let Some(arguments) = item.get("arguments").and_then(Value::as_str) {
                        state.arguments = arguments.to_string();
                    }
                }
            }
            "response.function_call_arguments.delta" => {
                if let Some(item_id) = value.get("item_id").and_then(Value::as_str) {
                    let state = self.tools.entry(item_id.to_string()).or_default();
                    if let Some(call_id) = value.get("call_id").and_then(Value::as_str) {
                        state.call_id = call_id.to_string();
                    }
                    if let Some(name) = value.get("name").and_then(Value::as_str) {
                        state.name = name.to_string();
                    }
                    if let Some(delta) = value.get("delta").and_then(Value::as_str) {
                        state.arguments.push_str(delta);
                    }
                }
            }
            "response.function_call_arguments.done" => {
                if let Some(item_id) = value.get("item_id").and_then(Value::as_str) {
                    let mut state = self.tools.remove(item_id).unwrap_or_default();
                    if let Some(call_id) = value.get("call_id").and_then(Value::as_str) {
                        state.call_id = call_id.to_string();
                    }
                    if let Some(name) = value.get("name").and_then(Value::as_str) {
                        state.name = name.to_string();
                    }
                    if let Some(arguments) = value.get("arguments").and_then(Value::as_str) {
                        state.arguments = arguments.to_string();
                    }
                    self.emit_tool(state, item_id);
                }
            }
            "response.output_item.done" => {
                if let Some(item) = value.get("item")
                    && item.get("type").and_then(Value::as_str) == Some("function_call")
                {
                    let item_id = item.get("id").and_then(Value::as_str).unwrap_or_default();
                    if !item_id.is_empty() && self.tools.contains_key(item_id) {
                        let state = self.tools.remove(item_id).unwrap_or_default();
                        self.emit_tool(state, item_id);
                    }
                }
            }
            "response.subscription_usage" => {
                if let Some(detail) = subscription_usage_detail(&value) {
                    self.pending.push(StreamEvent::StatusDetail { detail });
                }
            }
            "response.completed" | "response.incomplete" => {
                if self.thinking {
                    self.pending.push(StreamEvent::ThinkingEnd);
                    self.thinking = false;
                }
                let response = value.get("response").unwrap_or(&value);
                if let Some(usage) = response.get("usage") {
                    let input_tokens = usage.get("input_tokens").and_then(Value::as_u64);
                    let output_tokens = usage.get("output_tokens").and_then(Value::as_u64);
                    let cache_read_input_tokens = usage
                        .pointer("/input_tokens_details/cached_tokens")
                        .and_then(Value::as_u64);
                    let cache_creation_input_tokens = usage
                        .pointer("/input_tokens_details/cache_write_tokens")
                        .and_then(Value::as_u64);
                    if input_tokens.is_some()
                        || output_tokens.is_some()
                        || cache_read_input_tokens.is_some()
                        || cache_creation_input_tokens.is_some()
                    {
                        self.pending.push(StreamEvent::TokenUsage {
                            input_tokens,
                            output_tokens,
                            cache_read_input_tokens,
                            cache_creation_input_tokens,
                        });
                    }
                }
                let reason = response
                    .get("incomplete_details")
                    .and_then(|details| details.get("reason"))
                    .and_then(Value::as_str)
                    .map(str::to_string);
                self.pending.push(StreamEvent::MessageEnd {
                    stop_reason: reason,
                });
                self.ended = true;
            }
            "response.failed" | "response.error" | "error" => {
                if self.thinking {
                    self.pending.push(StreamEvent::ThinkingEnd);
                    self.thinking = false;
                }
                let (message, retry_after_secs) =
                    jcode_provider_openai::stream::extract_error_with_retry(&value);
                self.pending.push(StreamEvent::Error {
                    message,
                    retry_after_secs,
                });
                self.ended = true;
            }
            _ => {}
        }
    }

    fn emit_tool(&mut self, state: ToolState, fallback_id: &str) {
        if state.name.is_empty() {
            return;
        }
        self.pending.push(StreamEvent::ToolUseStart {
            id: sanitize_tool_id(if state.call_id.is_empty() {
                fallback_id
            } else {
                &state.call_id
            }),
            name: state.name,
        });
        self.pending
            .push(StreamEvent::ToolInputDelta(if state.arguments.is_empty() {
                "{}".to_string()
            } else {
                state.arguments
            }));
        self.pending.push(StreamEvent::ToolUseEnd);
    }

    fn next_event(&mut self) -> Option<StreamEvent> {
        if !self.pending.is_empty() {
            return Some(self.pending.remove(0));
        }
        while let Some((pos, separator_len)) = [
            self.buffer
                .windows(2)
                .position(|bytes| bytes == b"\n\n")
                .map(|pos| (pos, 2)),
            self.buffer
                .windows(4)
                .position(|bytes| bytes == b"\r\n\r\n")
                .map(|pos| (pos, 4)),
        ]
        .into_iter()
        .flatten()
        .min_by_key(|(pos, _)| *pos)
        {
            let raw = String::from_utf8_lossy(&self.buffer[..pos]).into_owned();
            self.buffer.drain(..pos + separator_len);
            let data = raw
                .lines()
                .filter_map(|line| line.strip_prefix("data:"))
                .map(str::trim_start)
                .collect::<Vec<_>>()
                .join("\n");
            if data.is_empty() || data == "[DONE]" {
                continue;
            }
            self.parse_event(&data);
            if !self.pending.is_empty() {
                return Some(self.pending.remove(0));
            }
        }
        None
    }
}

/// Only display measured percentages. A missing/invalid window is unknown,
/// never zero usage, and quota percentages are not a dollar-cost estimate.
fn subscription_usage_detail(value: &Value) -> Option<String> {
    let usage = value
        .get("usage")
        .or_else(|| value.get("subscription_usage"))
        .unwrap_or(value);
    let mut windows = Vec::new();
    for (key, label) in [("window", "window"), ("weekly", "weekly")] {
        let Some(window) = usage.get(key) else {
            continue;
        };
        let Some(percent) = window
            .get("used_percent")
            .and_then(Value::as_f64)
            .filter(|value| value.is_finite() && (0.0..=100.0).contains(value))
        else {
            continue;
        };
        let label = if key == "window" {
            window
                .get("window_duration_mins")
                .and_then(Value::as_u64)
                .filter(|minutes| *minutes > 0 && *minutes <= 10_080)
                .map(|minutes| format!("{minutes}min"))
                .unwrap_or_else(|| label.to_string())
        } else {
            label.to_string()
        };
        let reset = window
            .get("resets_at")
            .and_then(Value::as_u64)
            .filter(|timestamp| *timestamp > 0)
            .map(|timestamp| format!(" (resets at Unix {timestamp})"))
            .unwrap_or_default();
        windows.push(format!("{label} {percent:.1}% used{reset}"));
    }
    (!windows.is_empty()).then(|| format!("Muse quota: {}", windows.join(", ")))
}

impl Stream for ResponsesStream {
    type Item = anyhow::Result<StreamEvent>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        loop {
            if let Some(event) = self.next_event() {
                return Poll::Ready(Some(Ok(event)));
            }
            if self.ended {
                return Poll::Ready(None);
            }
            match self.inner.as_mut().poll_next(cx) {
                Poll::Ready(Some(Ok(bytes))) => {
                    self.buffer.extend_from_slice(&bytes);
                }
                Poll::Ready(Some(Err(error))) => {
                    return Poll::Ready(Some(Err(anyhow::anyhow!("Stream error: {error}"))));
                }
                Poll::Ready(None) => {
                    if !self.buffer.is_empty() {
                        let tail = std::mem::take(&mut self.buffer);
                        self.parse_event(String::from_utf8_lossy(&tail).trim());
                        if !self.pending.is_empty() {
                            return Poll::Ready(Some(Ok(self.pending.remove(0))));
                        }
                    }
                    if !self.ended {
                        if self.thinking {
                            self.pending.push(StreamEvent::ThinkingEnd);
                            self.thinking = false;
                            if !self.pending.is_empty() {
                                return Poll::Ready(Some(Ok(self.pending.remove(0))));
                            }
                        }
                        self.ended = true;
                        return Poll::Ready(Some(Ok(StreamEvent::MessageEnd {
                            stop_reason: None,
                        })));
                    }
                    return Poll::Ready(None);
                }
                Poll::Pending => return Poll::Pending,
            }
        }
    }
}

#[cfg(test)]
mod tests;

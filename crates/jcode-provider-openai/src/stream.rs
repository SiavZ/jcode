// Purpose: Buffer HTTP bytes into Responses events and hold the parser state shared by HTTP and WebSocket transports.
// Invariants: Keep split UTF-8 intact and count every nonempty transport chunk as activity.
// Outbound module/file tree:
// crates/jcode-provider-openai/src/stream.rs
// ├── crates/jcode-core/src/util.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-openai/src/resolved_model_tests.rs
// ├── crates/jcode-provider-openai/src/stream/events.rs
// ├── crates/jcode-provider-openai/src/stream/metadata.rs
// ├── crates/jcode-provider-openai/src/stream/output.rs
// ├── crates/jcode-provider-openai/src/stream/tools.rs
// ├── crates/jcode-provider-openai/src/stream_benchmarks.rs
// ├── crates/jcode-provider-openai/src/stream_citation_tests.rs
// ├── crates/jcode-provider-openai/src/stream_tests.rs
// ├── crates/jcode-provider-openai/src/stream_text.rs
// ├── crates/jcode-provider-openai/src/stream_tool_tests.rs
// ├── crates/jcode-provider-openai/src/text_framing_tests.rs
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
// ├── crates/jcode-provider-openai/src/stream/events.rs
// ├── crates/jcode-provider-openai/src/stream_benchmarks.rs
// ├── crates/jcode-provider-openai/src/stream_citation_tests.rs
// ├── crates/jcode-provider-openai/src/stream_tests.rs
// ├── crates/jcode-provider-openai/src/stream_tests/usage.rs
// ├── crates/jcode-provider-openai/src/stream_tool_tests.rs
// ├── crates/jcode-provider-openai/src/stream_tool_tests/identity.rs
// ├── crates/jcode-provider-openai/src/text_framing_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_sse_stream/attempt.rs
// └── crates/jcode-tui/src/tui/app/compaction_notice_tests.rs
use anyhow::Result;
use bytes::Bytes;
use futures::Stream;
use jcode_message_types::StreamEvent;
use serde::Deserialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet, VecDeque};
use std::pin::Pin;
use std::task::{Context as TaskContext, Poll};

mod events;
mod metadata;
mod output;
mod tools;

use events::parse_event;
#[cfg(test)]
use metadata::cache_response_evidence;
pub use metadata::{extract_error_with_retry, extract_usage_from_response};
pub use output::handle_openai_output_item;
pub use tools::StreamingToolCallState;

#[path = "stream_text.rs"]
mod text;
pub use text::ResponseText;

#[derive(Deserialize, Debug)]
struct ResponseSseEvent {
    #[serde(rename = "type")]
    kind: String,
    item: Option<Value>,
    delta: Option<String>,
    item_id: Option<String>,
    output_index: Option<u64>,
    content_index: Option<Value>,
    annotation: Option<Value>,
    annotations: Option<Value>,
    part: Option<Value>,
    text: Option<Value>,
    summary_index: Option<u64>,
    call_id: Option<String>,
    name: Option<String>,
    arguments: Option<String>,
    input: Option<String>,
    response: Option<Value>,
}

pub fn parse_openai_response_event(
    data: &str,
    response_text: &mut ResponseText,
    saw_thinking_delta: &mut bool,
    streaming_tool_calls: &mut HashMap<String, StreamingToolCallState>,
    completed_tool_items: &mut HashSet<String>,
    pending: &mut VecDeque<StreamEvent>,
) -> Option<StreamEvent> {
    parse_event(
        data,
        response_text,
        saw_thinking_delta,
        streaming_tool_calls,
        completed_tool_items,
        pending,
        &mut EventMetadata::default(),
    )
}

#[derive(Default)]
struct EventMetadata {
    model: Option<String>,
    persistent: bool,
    // A previous message's late citations and boundary precede any next item.
    before: VecDeque<StreamEvent>,
    // Only stateless, client-executed tools need complete output replay. Keep
    // it on this stream, never in general provider-native history or logs.
    output: Option<Vec<Value>>,
    completed: bool,
}

pub struct OpenAIResponsesStream {
    metadata: EventMetadata,
    last_transport_activity: std::time::Instant,
    transport_bytes: u64,
    inner: Pin<Box<dyn Stream<Item = Result<Bytes, reqwest::Error>> + Send>>,
    buffer: String,
    /// Carries incomplete multi-byte UTF-8 sequences across chunk boundaries
    /// so split CJK characters are not dropped (#609).
    utf8: jcode_core::util::Utf8StreamDecoder,
    pending: VecDeque<StreamEvent>,
    resolved_model: Option<String>,
    response_text: ResponseText,
    saw_thinking_delta: bool,
    streaming_tool_calls: HashMap<String, StreamingToolCallState>,
    completed_tool_items: HashSet<String>,
}

impl OpenAIResponsesStream {
    pub fn new(stream: impl Stream<Item = Result<Bytes, reqwest::Error>> + Send + 'static) -> Self {
        Self {
            metadata: EventMetadata::default(),
            last_transport_activity: std::time::Instant::now(),
            transport_bytes: 0,
            inner: Box::pin(futures::StreamExt::fuse(stream)),
            buffer: String::new(),
            utf8: jcode_core::util::Utf8StreamDecoder::new(),
            pending: VecDeque::new(),
            resolved_model: None,
            response_text: ResponseText::default(),
            saw_thinking_delta: false,
            streaming_tool_calls: HashMap::new(),
            completed_tool_items: HashSet::new(),
        }
    }

    /// Only native Persistent Responses support replay of hosted clock state.
    pub fn with_persistent_reasoning(mut self, persistent: bool) -> Self {
        self.metadata.persistent = persistent;
        self
    }

    pub fn capture_output(&mut self) {
        self.metadata.output = Some(Vec::new());
    }

    /// A truncated response or bare [DONE] is not authorization to execute a call.
    pub fn take_completed_output(&mut self) -> Option<Vec<Value>> {
        self.metadata
            .output
            .take()
            .filter(|_| self.metadata.completed)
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

        while let Some(event_str) = jcode_core::util::take_sse_event(&mut self.buffer) {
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
            if let Some(event) = parse_event(
                &data,
                &mut self.response_text,
                &mut self.saw_thinking_delta,
                &mut self.streaming_tool_calls,
                &mut self.completed_tool_items,
                &mut self.pending,
                &mut self.metadata,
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
                    let this = &mut *self;
                    this.buffer.push_str(&this.utf8.flush());
                    // The last event may lack its closing blank line.
                    let end = this.buffer.trim_end().len();
                    if end > 0 {
                        this.buffer.truncate(end);
                        this.buffer.push_str("\n\n");
                        continue;
                    }
                    this.response_text.finish(None, &mut this.pending);
                    return Poll::Ready(this.pending.pop_front().map(Ok));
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

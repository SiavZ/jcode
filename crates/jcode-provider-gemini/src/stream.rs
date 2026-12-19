// Purpose: Turn decoded candidates into ordered text, thought, model, token and tool events and classify the terminal outcome.
// Invariants: Close open thinking before answers or tools, preserve signatures and distinguish blocked, pseudo-call and retryable empty outcomes.
// Outbound module/file tree:
// crates/jcode-provider-gemini/src/stream.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-gemini/src/contents.rs
// ├── crates/jcode-provider-gemini/src/lib.rs
// ├── crates/jcode-provider-gemini/src/stream/sse.rs
// ├── crates/jcode-provider-gemini/src/stream/tests.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-gemini/src/stream.rs
// ├── crates/jcode-provider-antigravity/src/lib.rs
// ├── crates/jcode-provider-gemini-runtime/src/lib.rs
// ├── crates/jcode-provider-gemini-runtime/src/lib_provider_impl.rs
// ├── crates/jcode-provider-gemini/src/lib.rs
// └── crates/jcode-provider-gemini/src/stream/tests.rs
//! Shared SSE framing and chunk-to-[`StreamEvent`] decoding for Gemini
//! `streamGenerateContent?alt=sse` (both Cloud Code / Antigravity envelope
//! responses and direct Developer API responses).

use crate::{GeminiPromptFeedback, GeminiUsageMetadata, VertexGenerateContentResponse};
use jcode_message_types::StreamEvent;
use std::time::Instant;

mod sse;
pub use sse::{GeminiSseEnvelope, GeminiSseParser, decode_sse_chunk};

/// Whether `text` starts with the recovery marker `[previous tool call] <name>(`
/// used when unsigned historical tool calls were downgraded to text (#845).
pub fn is_pseudo_tool_call_text(text: &str) -> bool {
    let Some(call) = text.trim_start().strip_prefix("[previous tool call]") else {
        return false;
    };
    let call = call.trim_start();
    let name_len = call
        .chars()
        .take_while(|ch| ch.is_ascii_alphanumeric() || *ch == '_' || *ch == '-')
        .map(char::len_utf8)
        .sum::<usize>();
    name_len > 0 && call[name_len..].trim_start().starts_with('(')
}

/// Whether `text` could still become a pseudo-tool-call once more streamed
/// characters are appended. Returns `false` immediately on chunk #1 for any
/// normal response that does not start with `[`.
pub fn may_become_pseudo_tool_call(text: &str) -> bool {
    const MARKER: &str = "[previous tool call]";
    let trimmed = text.trim_start();
    if trimmed.is_empty() {
        return true;
    }
    if trimmed.len() < MARKER.len() {
        return MARKER.starts_with(trimmed);
    }
    let Some(after_marker) = trimmed.strip_prefix(MARKER) else {
        return false;
    };
    let call = after_marker.trim_start();
    if call.is_empty() {
        return true;
    }
    let name_len = call
        .chars()
        .take_while(|ch| ch.is_ascii_alphanumeric() || *ch == '_' || *ch == '-')
        .map(char::len_utf8)
        .sum::<usize>();
    if name_len == 0 {
        return false;
    }
    let rest = call[name_len..].trim_start();
    rest.is_empty() || rest.starts_with('(')
}

/// Result of feeding one decoded SSE response chunk into [`GeminiStreamAccumulator`].
#[derive(Debug)]
pub struct GeminiChunkResult {
    pub events: Vec<StreamEvent>,
    /// True when the pseudo-tool-call guard matched before any answer text was
    /// emitted; callers should flush `events` (e.g. closing an open thinking
    /// block) and retry with forced native function calling.
    pub pseudo_tool_call_detected: bool,
}

/// Final outcome when the SSE stream reaches EOF.
#[derive(Debug)]
pub enum GeminiStreamFinish {
    /// Normal completion; `events` ends with `StreamEvent::MessageEnd`.
    Completed { events: Vec<StreamEvent> },
    /// The stream ended with an abnormal `finish_reason` (e.g.
    /// `MALFORMED_FUNCTION_CALL`) and produced no answer text or tool calls.
    RetryableEmpty {
        finish_reason: String,
        finish_message: Option<String>,
        events: Vec<StreamEvent>,
    },
    /// A held prefix buffer resolved to a pseudo-tool-call at EOF.
    PseudoToolCall { events: Vec<StreamEvent> },
    /// Non-retryable stream failure (prompt blocked, no candidates, or safety
    /// stop with no content).
    Error {
        message: String,
        events: Vec<StreamEvent>,
    },
}

/// Stateful converter from Gemini SSE `VertexGenerateContentResponse` chunks
/// into jcode [`StreamEvent`]s.
pub struct GeminiStreamAccumulator {
    provider_label: &'static str,
    lowercase_stop_reason: bool,
    guard_pseudo_tool_call: bool,
    emitted_resolved_model: bool,
    thinking_open: bool,
    thinking_started_at: Option<Instant>,
    pending_signature: Option<String>,
    saw_candidate: bool,
    saw_content: bool,
    produced_output: bool,
    finish_reason: Option<String>,
    finish_message: Option<String>,
    prompt_feedback: Option<GeminiPromptFeedback>,
    pseudo_prefix_buf: String,
    pseudo_guard_settled: bool,
}

impl GeminiStreamAccumulator {
    pub fn new(
        provider_label: &'static str,
        lowercase_stop_reason: bool,
        guard_pseudo_tool_call: bool,
    ) -> Self {
        Self {
            provider_label,
            lowercase_stop_reason,
            guard_pseudo_tool_call,
            emitted_resolved_model: false,
            thinking_open: false,
            thinking_started_at: None,
            pending_signature: None,
            saw_candidate: false,
            saw_content: false,
            produced_output: false,
            finish_reason: None,
            finish_message: None,
            prompt_feedback: None,
            pseudo_prefix_buf: String::new(),
            pseudo_guard_settled: !guard_pseudo_tool_call,
        }
    }

    fn close_thinking(&mut self, events: &mut Vec<StreamEvent>) {
        if self.thinking_open {
            self.thinking_open = false;
            let duration_secs = self
                .thinking_started_at
                .take()
                .map(|started| started.elapsed().as_secs_f64())
                .unwrap_or(0.0);
            events.push(StreamEvent::ThinkingEnd);
            events.push(StreamEvent::ThinkingDone { duration_secs });
        }
    }

    fn emit_usage(usage: &GeminiUsageMetadata, events: &mut Vec<StreamEvent>) {
        let input_tokens = usage.input_token_count();
        let output_tokens = usage.output_token_count();
        let cache_read_input_tokens = usage.cached_content_token_count;
        if input_tokens.is_some() || output_tokens.is_some() || cache_read_input_tokens.is_some() {
            events.push(StreamEvent::TokenUsage {
                input_tokens,
                output_tokens,
                cache_read_input_tokens,
                cache_creation_input_tokens: None,
            });
        }
    }

    /// Process one decoded `VertexGenerateContentResponse` chunk from SSE.
    pub fn push_response(
        &mut self,
        response: VertexGenerateContentResponse,
        next_call_id: &mut impl FnMut() -> String,
    ) -> GeminiChunkResult {
        let mut events = Vec::new();

        if !self.emitted_resolved_model
            && let Some(model) = response
                .model_version
                .as_deref()
                .map(str::trim)
                .filter(|m| !m.is_empty())
        {
            self.emitted_resolved_model = true;
            events.push(StreamEvent::ResolvedModel {
                model: model.to_string(),
            });
        }

        if let Some(usage) = response.usage_metadata.as_ref() {
            Self::emit_usage(usage, &mut events);
        }

        if let Some(feedback) = response.prompt_feedback {
            self.prompt_feedback = Some(feedback);
        }

        let Some(candidate) = response
            .candidates
            .and_then(|mut candidates| candidates.drain(..).next())
        else {
            return GeminiChunkResult {
                events,
                pseudo_tool_call_detected: false,
            };
        };

        self.saw_candidate = true;
        if let Some(reason) = candidate
            .finish_reason
            .filter(|reason| !reason.trim().is_empty())
        {
            self.finish_reason = Some(reason);
        }
        if let Some(message) = candidate
            .finish_message
            .filter(|msg| !msg.trim().is_empty())
        {
            self.finish_message = Some(message);
        }

        if let Some(content) = candidate.content {
            self.saw_content = true;
            for part in content.parts {
                let part_signature = part
                    .thought_signature
                    .as_ref()
                    .filter(|sig| !sig.is_empty())
                    .cloned();

                if part.is_thought() {
                    if let Some(text) = part.text.filter(|text| !text.is_empty()) {
                        if !self.thinking_open {
                            self.thinking_open = true;
                            self.thinking_started_at = Some(Instant::now());
                            events.push(StreamEvent::ThinkingStart);
                        }
                        events.push(StreamEvent::ThinkingDelta(text));
                    }
                    if let Some(signature) = part_signature {
                        self.pending_signature = Some(signature);
                    }
                    continue;
                }

                if let Some(text) = part.text.filter(|text| !text.is_empty()) {
                    self.close_thinking(&mut events);
                    if self.guard_pseudo_tool_call && !self.pseudo_guard_settled {
                        self.pseudo_prefix_buf.push_str(&text);
                        if is_pseudo_tool_call_text(&self.pseudo_prefix_buf) {
                            self.pseudo_prefix_buf.clear();
                            return GeminiChunkResult {
                                events,
                                pseudo_tool_call_detected: true,
                            };
                        }
                        if !may_become_pseudo_tool_call(&self.pseudo_prefix_buf) {
                            self.pseudo_guard_settled = true;
                            let flushed = std::mem::take(&mut self.pseudo_prefix_buf);
                            self.produced_output = true;
                            events.push(StreamEvent::TextDelta(flushed));
                        }
                    } else {
                        self.produced_output = true;
                        events.push(StreamEvent::TextDelta(text));
                    }
                }

                if let Some(function_call) = part.function_call {
                    self.close_thinking(&mut events);
                    if !self.pseudo_prefix_buf.is_empty() {
                        let flushed = std::mem::take(&mut self.pseudo_prefix_buf);
                        self.pseudo_guard_settled = true;
                        events.push(StreamEvent::TextDelta(flushed));
                    } else {
                        self.pseudo_guard_settled = true;
                    }
                    self.produced_output = true;
                    let signature = part_signature.or_else(|| self.pending_signature.take());
                    let raw_call_id = function_call
                        .id
                        .filter(|id| !id.is_empty())
                        .unwrap_or_else(&mut *next_call_id);
                    let call_id = jcode_message_types::sanitize_tool_id(&raw_call_id);
                    events.push(StreamEvent::ToolUseStart {
                        id: call_id,
                        name: function_call.name,
                    });
                    events.push(StreamEvent::ToolInputDelta(function_call.args.to_string()));
                    events.push(StreamEvent::ToolUseEnd);
                    if let Some(signature) = signature {
                        events.push(StreamEvent::ToolUseSignature(signature));
                    }
                } else if let Some(signature) = part_signature {
                    // Standalone signature part; remember it for the next
                    // function call in this candidate or emit as a
                    // ThinkingSignatureDelta at end-of-stream.
                    self.pending_signature = Some(signature);
                }
            }
        }

        GeminiChunkResult {
            events,
            pseudo_tool_call_detected: false,
        }
    }

    /// Finalize the stream after EOF and produce trailing events + terminal status.
    pub fn finish(&mut self) -> GeminiStreamFinish {
        let mut events = Vec::new();

        if !self.pseudo_prefix_buf.is_empty() {
            let buffered = std::mem::take(&mut self.pseudo_prefix_buf);
            if self.guard_pseudo_tool_call && is_pseudo_tool_call_text(&buffered) {
                self.close_thinking(&mut events);
                return GeminiStreamFinish::PseudoToolCall { events };
            }
            self.produced_output = true;
            events.push(StreamEvent::TextDelta(buffered));
        }

        self.close_thinking(&mut events);

        if let Some(signature) = self.pending_signature.take() {
            events.push(StreamEvent::ThinkingSignatureDelta(signature));
        }

        if !self.saw_candidate {
            if let Some(feedback) = self.prompt_feedback.as_ref() {
                let block_reason = feedback.block_reason.as_deref().unwrap_or("unspecified");
                let detail = feedback
                    .block_reason_message
                    .as_deref()
                    .filter(|msg| !msg.trim().is_empty())
                    .map(|msg| format!(": {}", msg.trim()))
                    .unwrap_or_default();
                return GeminiStreamFinish::Error {
                    message: format!(
                        "{} blocked the prompt ({block_reason}){detail}",
                        self.provider_label
                    ),
                    events,
                };
            }
            return GeminiStreamFinish::Error {
                message: format!(
                    "{} returned no candidates for streamGenerateContent",
                    self.provider_label
                ),
                events,
            };
        }

        if !self.saw_content
            && matches!(
                self.finish_reason.as_deref(),
                Some("SAFETY" | "BLOCKLIST" | "PROHIBITED_CONTENT" | "SPII" | "RECITATION")
            )
        {
            let reason = self.finish_reason.as_deref().unwrap_or("unknown");
            let detail = self
                .finish_message
                .as_deref()
                .filter(|msg| !msg.trim().is_empty())
                .map(|msg| format!(": {}", msg.trim()))
                .unwrap_or_default();
            return GeminiStreamFinish::Error {
                message: format!(
                    "{} stopped without content ({reason}){detail}",
                    self.provider_label
                ),
                events,
            };
        }

        if !self.produced_output {
            let abnormal = self
                .finish_reason
                .as_deref()
                .map(|reason| {
                    !matches!(
                        reason.to_ascii_uppercase().as_str(),
                        "STOP" | "MAX_TOKENS" | "FINISH_REASON_UNSPECIFIED" | ""
                    )
                })
                .unwrap_or(false);
            if abnormal {
                return GeminiStreamFinish::RetryableEmpty {
                    finish_reason: self
                        .finish_reason
                        .clone()
                        .unwrap_or_else(|| "unknown".to_string()),
                    finish_message: self.finish_message.clone(),
                    events,
                };
            }
        }

        let stop_reason = self.finish_reason.as_ref().map(|reason| {
            if self.lowercase_stop_reason {
                reason.to_lowercase()
            } else {
                reason.clone()
            }
        });
        events.push(StreamEvent::MessageEnd { stop_reason });
        GeminiStreamFinish::Completed { events }
    }
}

#[cfg(test)]
mod tests;

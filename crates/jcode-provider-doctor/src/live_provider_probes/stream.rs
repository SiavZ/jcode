// Purpose: Fold provider events into text, usage, reasoning signals and correlated tool calls.
// Invariants: Keep tool signatures with their calls, return native tool results and drain late usage after message end.
// Outbound module/file tree:
// crates/jcode-provider-doctor/src/live_provider_probes/stream.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── external: anyhow [runtime]
// ├── external: futures [runtime]
// ├── external: serde_json [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-doctor/src/live_provider_probes/stream.rs
// ├── crates/jcode-provider-doctor/src/live_provider_probes.rs
// ├── crates/jcode-provider-doctor/src/live_provider_probes/antigravity.rs
// ├── crates/jcode-provider-doctor/src/live_provider_probes/claude.rs
// ├── crates/jcode-provider-doctor/src/live_provider_probes/native.rs
// ├── crates/jcode-provider-doctor/src/live_provider_probes/tests.rs
// ├── crates/jcode-provider-doctor/src/live_provider_probes/tools.rs
// └── crates/jcode-provider-doctor/src/live_provider_probes_tool_replay.rs
use anyhow::{Context, anyhow};
use jcode_base::message::{Message, StreamEvent, ToolDefinition};
use jcode_base::provider::Provider;

/// Convert the provider's streamed token-usage event into the OpenAI-style
/// `usage` evidence object the ledger/spend accounting already understands
/// (`input_tokens`/`output_tokens`, mirrored into `prompt_tokens`/
/// `completion_tokens`).
pub(super) fn usage_evidence(
    input_tokens: u64,
    output_tokens: u64,
    cache_read: u64,
    cache_creation: u64,
) -> serde_json::Value {
    serde_json::json!({
        "input_tokens": input_tokens,
        "output_tokens": output_tokens,
        "prompt_tokens": input_tokens,
        "completion_tokens": output_tokens,
        "total_tokens": input_tokens + output_tokens,
        "cache_read_input_tokens": cache_read,
        "cache_creation_input_tokens": cache_creation,
    })
}

/// Outcome of consuming a native Claude stream for a single probe.
#[derive(Default)]
pub(super) struct NativeClaudeStreamOutcome {
    pub(super) text: String,
    pub(super) chunk_count: usize,
    /// Number of thinking deltas seen (extended/adaptive thinking). Useful when
    /// a turn is consumed entirely by reasoning and emits no visible text.
    pub(super) thinking_chunk_count: usize,
    /// Length of streamed reasoning text (sum of `ThinkingDelta` payloads).
    /// Distinct from `thinking_chunk_count`: a provider can emit a single empty
    /// `ThinkingStart`/`ThinkingEnd` pair without ever streaming visible
    /// reasoning text, which we must classify as `opaque`/`none`, not `streamed`.
    pub(super) reasoning_text_len: usize,
    /// Saw an *opaque* reasoning signal: a `thought_signature` (Gemini-3), a
    /// `ThinkingSignatureDelta`, or an `OpenAIReasoning` item. This is the
    /// evidence that the model reasoned even though it never streamed the text.
    pub(super) saw_reasoning_signal: bool,
    /// Total stream events observed, for diagnosing empty/odd streams.
    pub(super) total_events: usize,
    pub(super) saw_message_end: bool,
    pub(super) stop_reason: Option<String>,
    pub(super) tool_calls: Vec<NativeClaudeToolCall>,
    pub(super) input_tokens: u64,
    pub(super) output_tokens: u64,
    pub(super) cache_read: u64,
    pub(super) cache_creation: u64,
}

#[cfg(test)]
#[test]
fn borrowed_stop_reason_evidence_matches_legacy_and_retains_source() {
    for stop_reason in [None, Some(String::new()), Some("end_turn 🦀".to_string())] {
        let mut outcome = NativeClaudeStreamOutcome {
            stop_reason,
            ..Default::default()
        };
        let legacy = serde_json::json!(outcome.stop_reason.clone());
        let evidence = serde_json::json!(outcome.stop_reason);
        assert_eq!(evidence, legacy);
        assert_eq!(
            serde_json::to_vec(&evidence).unwrap(),
            serde_json::to_vec(&legacy).unwrap()
        );
        assert_eq!(outcome.stop_reason.as_deref(), legacy.as_str());
        outcome.stop_reason = Some("changed after serialization".to_string());
        assert_eq!(evidence, legacy);
    }
}

#[derive(Clone)]
pub(super) struct NativeClaudeToolCall {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) input_json: String,
    /// Gemini 3 "thought signature" replayed back on the matching `functionCall`
    /// part in later turns. The Antigravity/Cloud Code backend rejects a
    /// follow-up turn whose tool_use omits it. `None` for providers (e.g.
    /// Claude) that do not emit thought signatures.
    pub(super) thought_signature: Option<String>,
}

impl NativeClaudeStreamOutcome {
    pub(super) fn usage_evidence(&self) -> Option<serde_json::Value> {
        if self.input_tokens == 0 && self.output_tokens == 0 {
            return None;
        }
        Some(usage_evidence(
            self.input_tokens,
            self.output_tokens,
            self.cache_read,
            self.cache_creation,
        ))
    }

    /// Compact, secret-free description of what the stream produced, for failure
    /// messages (`stop_reason`, event/text/thinking counts).
    pub(super) fn diagnostics(&self) -> String {
        format!(
            "stop_reason={:?}, events={}, text_deltas={}, thinking_deltas={}, tool_calls={}",
            self.stop_reason,
            self.total_events,
            self.chunk_count,
            self.thinking_chunk_count,
            self.tool_calls.len()
        )
    }

    /// Did any captured tool call carry a Gemini-3 `thought_signature`? This is
    /// an opaque reasoning signal even when the model streamed no reasoning text.
    fn any_tool_signature(&self) -> bool {
        self.tool_calls
            .iter()
            .any(|call| call.thought_signature.is_some())
    }

    /// Classify how this turn exposed the model's reasoning:
    /// - `streamed`: streamed visible reasoning text (`ThinkingDelta`).
    /// - `opaque`: no reasoning text, but an opaque reasoning signal was present
    ///   (a `thought_signature`, a `ThinkingSignatureDelta`, or an
    ///   `OpenAIReasoning` item). Legitimate and common (Gemini-3, OpenAI).
    /// - `none`: neither was observed.
    ///
    /// All three are valid; the reasoning checkpoint records the classification
    /// and never fails on `none`.
    pub(super) fn reasoning_capability(&self) -> &'static str {
        if self.reasoning_text_len > 0 {
            "streamed"
        } else if self.saw_reasoning_signal || self.any_tool_signature() {
            "opaque"
        } else {
            "none"
        }
    }
}

/// Drive any native [`Provider`] runtime's `complete` and fold the resulting
/// stream into a single outcome, surfacing any provider-emitted error as a hard
/// failure.
///
/// Shared by the native Claude and native Antigravity probes: both drive the
/// production provider runtime (auth, request shaping, SSE/stream translation,
/// tool-name mapping) rather than re-implementing the wire protocol, so the
/// doctor exercises the exact code path a real session uses.
pub(super) async fn consume_native_stream(
    provider: &dyn Provider,
    messages: &[Message],
    tools: &[ToolDefinition],
    system: &str,
    timeout: std::time::Duration,
) -> anyhow::Result<NativeClaudeStreamOutcome> {
    use futures::StreamExt;

    let mut stream = provider
        .complete(messages, tools, system, None)
        .await
        .context("open native provider stream")?;

    tokio::time::timeout(timeout, async move {
        let mut outcome = NativeClaudeStreamOutcome::default();
        let mut current_tool: Option<String> = None;
        let mut pending_tools = std::collections::HashMap::<String, NativeClaudeToolCall>::new();
        while let Some(event) = stream.next().await {
            outcome.total_events += 1;
            let event = event.context("native provider stream event error")?;
            let input_id = match &event {
                StreamEvent::ToolInputDeltaFor { id, .. } | StreamEvent::ToolUseEndFor { id } => {
                    Some(id.clone())
                }
                _ => current_tool.clone(),
            };
            match event {
                StreamEvent::TextDelta(text) => {
                    outcome.chunk_count += 1;
                    outcome.text.push_str(&text);
                }
                StreamEvent::TextSuffixReplace { old_text, new_text } => {
                    jcode_base::message::replace_text_suffix(
                        &mut outcome.text,
                        &old_text,
                        &new_text,
                    );
                }
                StreamEvent::ThinkingDelta(text) => {
                    outcome.thinking_chunk_count += 1;
                    outcome.reasoning_text_len += text.len();
                }
                // Opaque reasoning signals: the model reasoned but the runtime
                // surfaces only a signature/encrypted item, not readable text.
                StreamEvent::ThinkingSignatureDelta(signature) => {
                    if !signature.is_empty() {
                        outcome.saw_reasoning_signal = true;
                    }
                }
                StreamEvent::OpenAIReasoning { .. } => {
                    outcome.saw_reasoning_signal = true;
                }
                StreamEvent::ToolUseStart { id, name } => {
                    current_tool = Some(id.clone());
                    pending_tools.insert(
                        id.clone(),
                        NativeClaudeToolCall {
                            id,
                            name,
                            input_json: String::new(),
                            thought_signature: None,
                        },
                    );
                }
                StreamEvent::ToolInputDelta(fragment)
                | StreamEvent::ToolInputDeltaFor {
                    delta: fragment, ..
                } => {
                    if let Some(tool) = input_id.as_ref().and_then(|id| pending_tools.get_mut(id)) {
                        tool.input_json.push_str(&fragment);
                    }
                }
                StreamEvent::ToolUseEnd | StreamEvent::ToolUseEndFor { .. } => {
                    if let Some(tool) = input_id.as_ref().and_then(|id| pending_tools.remove(id)) {
                        outcome.tool_calls.push(tool);
                    }
                }
                StreamEvent::ToolUseSignatureFor { id, signature } => {
                    if !signature.is_empty() {
                        if let Some(tool) = pending_tools.get_mut(&id) {
                            tool.thought_signature = Some(signature);
                        } else if let Some(tool) =
                            outcome.tool_calls.iter_mut().find(|tool| tool.id == id)
                        {
                            tool.thought_signature = Some(signature);
                        }
                    }
                }
                // Emitted after the matching `ToolUseEnd`; attach it to the most
                // recent tool call so probes can replay it on the next turn.
                StreamEvent::ToolUseSignature(signature) => {
                    if let Some(tool) = outcome.tool_calls.last_mut()
                        && !signature.is_empty()
                    {
                        tool.thought_signature = Some(signature);
                    }
                }
                // Native providers such as Cursor emit a complete tool call in
                // one event and keep their bidirectional stream open until the
                // caller sends a result. The production agent loop does that in
                // app-core; the doctor must do the same at this public boundary
                // or its live probe will deadlock waiting for MessageEnd.
                StreamEvent::NativeToolCall {
                    request_id,
                    tool_name,
                    input,
                } => {
                    outcome.tool_calls.push(NativeClaudeToolCall {
                        id: request_id.clone(),
                        name: tool_name,
                        input_json: input.to_string(),
                        thought_signature: None,
                    });
                    let sender = provider
                        .native_result_sender()
                        .context("native provider emitted a tool call without a result bridge")?;
                    sender
                        .send(jcode_base::provider::NativeToolResult::success(
                            request_id,
                            "TOOL_RESULT_TOKEN=42. Report this token back to confirm you read it."
                                .to_string(),
                        ))
                        .await
                        .context("send native provider tool result")?;
                }
                StreamEvent::TokenUsage {
                    input_tokens,
                    output_tokens,
                    cache_read_input_tokens,
                    cache_creation_input_tokens,
                } => {
                    if let Some(value) = input_tokens {
                        outcome.input_tokens = value;
                    }
                    if let Some(value) = output_tokens {
                        outcome.output_tokens = value;
                    }
                    if let Some(value) = cache_read_input_tokens {
                        outcome.cache_read = value;
                    }
                    if let Some(value) = cache_creation_input_tokens {
                        outcome.cache_creation = value;
                    }
                }
                StreamEvent::MessageEnd { stop_reason } => {
                    outcome.saw_message_end = true;
                    outcome.stop_reason = stop_reason;
                    // Do NOT break here: the Anthropic runtime emits the final
                    // `TokenUsage` event *after* `MessageEnd`, so we keep draining
                    // until the stream ends to capture token accounting for spend.
                }
                StreamEvent::Error { message, .. } => {
                    return Err(anyhow!(message));
                }
                _ => {}
            }
        }
        Ok(outcome)
    })
    .await
    .context("native provider stream timed out")?
}

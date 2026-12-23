// Purpose: Apply text, reasoning, usage, connection, retry and tool events to the current response.
// Invariants: Preview cumulative usage without settling it. Keep session IDs provisional until the attempt succeeds and discard drafts on rollback.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/turn/events.rs
// ├── crates/jcode-base/src/config/cache.rs
// ├── crates/jcode-base/src/kv_cache_monitor/wire.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-message-types/src/provider_native.rs
// ├── crates/jcode-message-types/src/stream.rs
// ├── crates/jcode-provider-core/src/completion_usage.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-tui-core/src/stream_buffer.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/cache_request.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state.rs
// ├── crates/jcode-tui/src/tui/app/input/reasoning_region.rs
// ├── crates/jcode-tui/src/tui/app/input/streaming.rs
// ├── crates/jcode-tui/src/tui/app/misc_ui.rs
// ├── crates/jcode-tui/src/tui/app/misc_ui/throughput.rs
// ├── crates/jcode-tui/src/tui/app/model_context_budget.rs
// ├── crates/jcode-tui/src/tui/app/response_output.rs
// ├── crates/jcode-tui/src/tui/app/serverless_serving.rs
// ├── crates/jcode-tui/src/tui/app/session_usage.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_debug_socket.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime_turn_stats.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime.rs
// ├── crates/jcode-tui/src/tui/app/turn/response.rs
// ├── crates/jcode-tui/src/tui/app/turn/tool_events.rs
// ├── crates/jcode-tui/src/tui/app/turn_prepared_turn.rs
// ├── crates/jcode-tui/src/tui/app/turn_receipts.rs
// ├── crates/jcode-tui/src/tui/app/turn_recovery.rs
// ├── crates/jcode-tui/src/tui/app/turn_streaming_tools.rs
// └── crates/jcode-tui/src/tui/backend/debug_events.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/turn/events.rs
// └── crates/jcode-tui/src/tui/app/turn.rs
use super::*;

pub(super) enum StreamStep {
    Continue,
    /// Repaint before checkpointing receipts.
    Redraw,
    /// A stale usage snapshot: skip the receipt checkpoint too.
    Skip,
}

impl StreamStep {
    pub(super) fn redraw_if(redraw: bool) -> Self {
        if redraw { Self::Redraw } else { Self::Continue }
    }
}

impl App {
    #[expect(
        clippy::too_many_arguments,
        reason = "Stream event handling borrows the turn loop's response, usage and serving state explicitly"
    )]
    pub(super) fn apply_turn_stream_event(
        &mut self,
        event: StreamEvent,
        response: &mut TurnResponse,
        call_usage: &mut jcode_provider_core::SimpleCompletionUsage,
        request: &super::receipts::InlineRequest,
        provider: &dyn Provider,
        serving_account: &mut Option<super::super::serverless_serving::Account>,
        eager_stream_redraw: bool,
    ) -> StreamStep {
        let mut redraw = false;
        match event {
            StreamEvent::TextDelta(text) => {
                self.note_output_for_cost(&text);
                self.streaming.response_output.text(&text);
                if !text.is_empty() {
                    self.usage_reset.openai_quota_rejected = false;
                }
                self.status = ProcessingStatus::Streaming;
                response.text_content.push_str(&text);
                self.resume_streaming_tps();
                // The buffer queues a CloseReasoning marker ahead of real
                // output so any open reasoning region closes in order as
                // the paced stream reveals.
                let ops = self.stream_buffer.push_text(&text);
                let revealed: Vec<String> = ops
                    .iter()
                    .filter_map(|op| match op {
                        crate::tui::stream_buffer::StreamOp::Text(chunk) => Some(chunk.clone()),
                        _ => None,
                    })
                    .collect();
                if self.apply_stream_ops(ops) {
                    for chunk in revealed {
                        self.broadcast_debug(crate::tui::backend::DebugEvent::TextDelta {
                            text: chunk,
                        });
                    }
                    redraw = eager_stream_redraw;
                }
            }
            StreamEvent::TextSuffixReplace { old_text, new_text } => {
                if response.provider_native_items.replace_text_suffix(
                    &mut response.text_content,
                    &old_text,
                    &new_text,
                ) {
                    let ops = self.stream_buffer.flush();
                    self.apply_stream_ops(ops);
                    let mut corrected = self.streaming.streaming_text.clone();
                    if crate::message::replace_text_suffix(&mut corrected, &old_text, &new_text)
                        .is_some()
                    {
                        self.replace_streaming_text(corrected);
                    }
                    redraw = eager_stream_redraw;
                }
            }
            StreamEvent::ToolUseStart { id, name } => {
                self.start_streamed_tool(response, id, name);
                redraw = eager_stream_redraw;
            }
            StreamEvent::ToolInputDelta(delta) => {
                self.note_output_for_cost(&delta);
                self.broadcast_debug(crate::tui::backend::DebugEvent::ToolInput {
                    delta: delta.clone(),
                });
                response.pending_tools.input(None, &delta);
            }
            StreamEvent::ToolInputDeltaFor { id, delta } => {
                self.note_output_for_cost(&delta);
                self.broadcast_debug(crate::tui::backend::DebugEvent::ToolInput {
                    delta: delta.clone(),
                });
                response.pending_tools.input(Some(&id), &delta);
            }
            StreamEvent::ToolUseEnd | StreamEvent::ToolUseEndFor { .. } => {
                let id = match &event {
                    StreamEvent::ToolUseEndFor { id } => Some(id.as_str()),
                    _ => None,
                };
                redraw = self.finish_streamed_tool(response, id) && eager_stream_redraw;
            }
            StreamEvent::ToolUseSignature(_) | StreamEvent::ToolUseSignatureFor { .. } => {
                let (id, signature) = match event {
                    StreamEvent::ToolUseSignatureFor { id, signature } => (Some(id), signature),
                    StreamEvent::ToolUseSignature(signature) => (
                        response.tool_calls.last().map(|tool| tool.id.clone()),
                        signature,
                    ),
                    _ => unreachable!(),
                };
                // Keyed signatures may arrive before or after completion.
                // Legacy signatures still target the last completed call.
                if !signature.is_empty()
                    && let Some(id) = id
                {
                    response.pending_tools.signature(&id, &signature);
                    for tool in response
                        .tool_calls
                        .iter_mut()
                        .chain(self.streaming_tool_calls.iter_mut())
                        .chain(
                            self.display_messages
                                .iter_mut()
                                .filter_map(|message| message.tool_data.as_mut()),
                        )
                        .filter(|tool| tool.id == id)
                    {
                        tool.thought_signature = Some(signature.clone());
                    }
                }
            }
            StreamEvent::InputIncludesCache(inclusive) => {
                call_usage.input_includes_cache.get_or_insert(inclusive);
            }
            StreamEvent::MeteredCost(nanos) => {
                self.cost.remote_call.response_only = request.response_only;
                self.observe_local_receipt(nanos);
            }
            StreamEvent::CacheWriteTtls(ttls) => {
                self.cost.remote_call.cache_write_ttls = Some(ttls);
            }
            StreamEvent::TokenUsage {
                input_tokens,
                output_tokens,
                cache_read_input_tokens,
                cache_creation_input_tokens,
            } => {
                // Compaction usage is refreshed once the attempt settles
                // (finish_inline_attempt), not on every snapshot.
                if !super::super::misc_ui::observe_call_usage(
                    call_usage,
                    input_tokens,
                    output_tokens,
                    cache_read_input_tokens,
                    cache_creation_input_tokens,
                ) {
                    return StreamStep::Skip;
                }
                self.cost.remote_call.response_only = request.response_only;
                self.preview_local_usage(call_usage);
                if let Some(output) = output_tokens.and(call_usage.output_tokens) {
                    self.streaming.streaming_output_tokens = output;
                    self.accumulate_streaming_output_tokens(
                        output,
                        &mut response.call_output_tokens_seen,
                    );
                }
                if let Some(context_tokens) = self.current_stream_context_tokens() {
                    self.check_context_warning(context_tokens);
                }
                self.broadcast_stream_usage();
            }
            StreamEvent::CacheObservation(observation) => {
                if let Some(request) = &mut self.kv_cache.pending_kv_cache_request
                    && let Some(signature) = &mut request.signature
                {
                    let previous = request.baseline.as_ref().and_then(|b| b.signature.as_ref());
                    signature
                        .wire
                        .observe(observation, previous.map(|s| &s.wire));
                }
            }
            StreamEvent::ConnectionType { connection } => {
                self.note_cache_connection(&connection, None);
                self.connection_type = Some(connection);
                self.update_terminal_title();
            }
            StreamEvent::ServingAccount { .. } => {
                // The provider records the serving identity before yielding this event.
                self.refresh_serverless_identity(serving_account.as_ref());
                *serving_account = self.serving_account();
                redraw = true;
            }
            StreamEvent::SoftInterruptRelayed { .. } => {}
            StreamEvent::ConnectionPhase { phase } => {
                self.stream_message_ended = false;
                let was_connecting = matches!(self.status, ProcessingStatus::Connecting(_));
                self.status = if matches!(phase, crate::message::ConnectionPhase::Streaming) {
                    self.connection_phase_started = None;
                    ProcessingStatus::Streaming
                } else {
                    // Measure "suspiciously long" per connection attempt:
                    // start the timer when entering the connecting group,
                    // not on every sub-phase transition.
                    if !was_connecting {
                        self.connection_phase_started = Some(Instant::now());
                    }
                    ProcessingStatus::Connecting(phase)
                };
                redraw = eager_stream_redraw;
            }
            StreamEvent::StatusDetail { detail } => {
                self.apply_status_detail(detail);
                redraw = eager_stream_redraw;
            }
            StreamEvent::ServiceTier { tier, requested } => {
                if tier != "auto" {
                    self.cost.remote_call.tier = Some(tier.clone());
                }
                self.remote_reported_service_tier = Some((requested, tier.clone()));
                self.status_detail = Some(format!("Provider tier: {tier}"));
            }
            StreamEvent::TextDone => {}
            StreamEvent::MessageEnd { stop_reason } => {
                self.streaming
                    .response_output
                    .finish(stop_reason.as_deref());
                self.pause_streaming_tps(true);
                self.stream_message_ended = true;
                redraw = eager_stream_redraw;
            }
            StreamEvent::ServingRoute { ref model, .. }
            | StreamEvent::ResolvedModel { ref model } => {
                if let StreamEvent::ServingRoute { auth_method, .. } = event {
                    response.serving_auth = Some(auth_method);
                }
                let family = self
                    .provider
                    .serving_provider()
                    .unwrap_or_else(|| self.provider.display_name());
                redraw = self.observe_serving_route(family, model, response.serving_auth);
                if matches!(event, StreamEvent::ResolvedModel { .. }) {
                    call_usage.resolved_model =
                        jcode_provider_core::nonempty_response_model(Some(model))
                            .map(str::to_string);
                }
            }
            StreamEvent::SessionId(sid) => {
                // Session metadata is not EOF. The SDK may still
                // deliver a receipt or an error before closing.
                response.response_session_id = Some(sid);
            }
            StreamEvent::Error { .. }
            | StreamEvent::RetryRollback { .. }
            | StreamEvent::NativeToolCall { .. } => {
                unreachable!("normalized by Attempt::accept or handled by the turn loop")
            }
            StreamEvent::ThinkingStart => {
                let start = Instant::now();
                self.resume_streaming_tps();
                self.thinking_start = Some(start);
                self.thinking_buffer.clear();
                self.thinking_prefix_emitted = false;
                // Always show Thinking in status bar
                self.status = ProcessingStatus::Thinking(start);
                self.broadcast_debug(crate::tui::backend::DebugEvent::ThinkingStart);
                redraw = eager_stream_redraw;
            }
            StreamEvent::ThinkingSignatureDelta(signature) => {
                if response.store_reasoning_content {
                    response.reasoning_signature.push_str(&signature);
                }
            }
            StreamEvent::ThinkingDelta(thinking_text) => {
                self.note_output_for_cost(&thinking_text);
                self.resume_streaming_tps();
                // Reflect active reasoning in the status line even when the
                // provider streams reasoning deltas without an explicit
                // ThinkingStart (e.g. OpenRouter, Bedrock) or when the
                // reasoning text itself is hidden by config.
                let thinking_start = *self.thinking_start.get_or_insert_with(Instant::now);
                let entered_thinking = !matches!(self.status, ProcessingStatus::Thinking(_));
                if entered_thinking {
                    self.status = ProcessingStatus::Thinking(thinking_start);
                }
                // Buffer thinking content for status/debug accounting.
                self.thinking_buffer.push_str(&thinking_text);
                // Only render thinking content if enabled in config. It is
                // paced through the same segment-aware StreamBuffer as the
                // answer text, so ordering is preserved without flushing
                // and bursts trickle in smoothly.
                if config().display.reasoning_enabled() {
                    let ops = self.stream_buffer.push_reasoning(&thinking_text);
                    self.apply_stream_ops(ops);
                }
                // Always capture reasoning text so it can be
                // persisted as a history-only trace, regardless
                // of provider replay support.
                response.reasoning_content.push_str(&thinking_text);
                // When reasoning text is hidden, the status flip to
                // "thinking…" is the only visible signal, so repaint
                // promptly on the first delta.
                redraw = entered_thinking && eager_stream_redraw;
            }
            StreamEvent::ThinkingEnd => {
                self.pause_streaming_tps(true);
                self.thinking_start = None;
                self.thinking_buffer.clear();
                self.broadcast_debug(crate::tui::backend::DebugEvent::ThinkingEnd);
            }
            StreamEvent::ThinkingDone { duration_secs: _ } => {
                if config().display.reasoning_enabled() {
                    // Queue the region close behind any still-buffered
                    // reasoning so it lands exactly after the final
                    // reasoning character reveals.
                    let ops = self.stream_buffer.push_close_reasoning();
                    self.apply_stream_ops(ops);
                }
                self.thinking_prefix_emitted = false;
                self.thinking_buffer.clear();
            }
            StreamEvent::OpenAIReasoning {
                id,
                summary,
                encrypted_content,
                status,
            } => {
                if response.store_reasoning_content {
                    response.provider_native_items.push_openai_reasoning(
                        response.text_content.len(),
                        id,
                        summary,
                        encrypted_content,
                        status,
                    );
                }
            }
            StreamEvent::Compaction {
                trigger,
                pre_tokens,
                openai_encrypted_content,
            } => {
                if let Some(encrypted_content) = openai_encrypted_content {
                    response.openai_native_compaction.get_or_insert_with(|| {
                        (encrypted_content, self.local_transcript_message_count())
                    });
                }
                // Flush any pending buffered text first
                let ops = self.stream_buffer.flush();
                self.apply_stream_ops(ops);
                let tokens_str = pre_tokens
                    .map(|t| format!(" (was {} tokens)", t))
                    .unwrap_or_default();
                let compact_msg = format!(
                    "📦 **Compaction complete** - context summarized ({}){}\n\n",
                    trigger, tokens_str
                );
                self.append_streaming_text(&compact_msg);
                self.context_warning_shown = false;
            }
            StreamEvent::UpstreamProvider { provider } => {
                // Store the upstream provider (e.g., Fireworks, Together)
                self.upstream_provider = Some(provider);
            }
            StreamEvent::ToolResult {
                tool_use_id,
                content,
                is_error,
            } => {
                self.receive_sdk_tool_result(response, tool_use_id, content, is_error);
            }
            StreamEvent::ProviderNative {
                provider: native_provider,
                item,
            } => {
                self.record_native_item(response, native_provider, item);
            }
            StreamEvent::GeneratedImage {
                id,
                path,
                metadata_path,
                output_format,
                revised_prompt,
            } => {
                self.display_generated_image(
                    response,
                    provider,
                    id,
                    path,
                    metadata_path,
                    output_format,
                    revised_prompt,
                );
                redraw = eager_stream_redraw;
            }
        }
        StreamStep::redraw_if(redraw)
    }

    /// A transient transport fault mid-stream: the provider replays the
    /// request from the top, so discard the partial attempt and stream the
    /// replay into a clean slate instead of duplicating output.
    pub(super) fn rollback_turn_attempt(
        &mut self,
        attempt: u32,
        max: u32,
        response: &mut TurnResponse,
        inference: &mut super::recovery::Attempt,
    ) {
        crate::logging::warn(&format!(
            "Retry rollback (attempt {}/{}): discarding partial streamed output ({} text chars, {} tool calls)",
            attempt,
            max,
            response.text_content.len(),
            response.tool_calls.len(),
        ));
        response.text_content.clear();
        response.tool_calls.clear();
        response.pending_tools.clear();
        response.generated_image_contexts.clear();
        response.reasoning_content.clear();
        response.reasoning_signature.clear();
        response.provider_native_items.clear();
        response.openai_native_compaction = None;
        response.call_output_tokens_seen = 0;
        response.response_session_id = None;
        response.serving_auth = None;
        inference.rollback(self);
        self.connection_phase_started = Some(Instant::now());
        self.status = ProcessingStatus::Connecting(crate::message::ConnectionPhase::Retrying {
            attempt,
            max,
        });
    }
}

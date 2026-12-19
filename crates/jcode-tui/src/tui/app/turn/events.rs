// Purpose: Apply text, reasoning, usage, connection, retry and tool events to the current response.
// Invariants: Account for failed attempt usage before rollback and finish on a session ID only after message end.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/turn/events.rs
// ├── crates/jcode-app-core/src/network_retry.rs
// ├── crates/jcode-base/src/config/cache.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-logging/src/watchdog.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-message-types/src/provider_native.rs
// ├── crates/jcode-message-types/src/stream.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-provider-core/src/simple_completion.rs
// ├── crates/jcode-telemetry-core/src/usage.rs
// ├── crates/jcode-tui-core/src/stream_buffer.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state.rs
// ├── crates/jcode-tui/src/tui/app/input/reasoning_region.rs
// ├── crates/jcode-tui/src/tui/app/input/streaming.rs
// ├── crates/jcode-tui/src/tui/app/local/usage.rs
// ├── crates/jcode-tui/src/tui/app/misc_ui/throughput.rs
// ├── crates/jcode-tui/src/tui/app/model_context_budget.rs
// ├── crates/jcode-tui/src/tui/app/run_shell/repaint.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_debug_socket.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime_turn_stats.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime.rs
// ├── crates/jcode-tui/src/tui/app/turn/network.rs
// ├── crates/jcode-tui/src/tui/app/turn/response.rs
// ├── crates/jcode-tui/src/tui/app/turn/tool_events.rs
// ├── crates/jcode-tui/src/tui/app/turn_prepared_turn.rs
// ├── crates/jcode-tui/src/tui/app/turn_streaming_tools.rs
// ├── crates/jcode-tui/src/tui/backend/debug_events.rs
// ├── external: anyhow [runtime]
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/turn/events.rs
// └── crates/jcode-tui/src/tui/app/turn.rs
use super::*;

pub(super) enum StreamStep {
    Continue,
    Finish,
    Retry,
}

impl App {
    #[expect(
        clippy::too_many_arguments,
        reason = "Stream event handling borrows the turn loop's response, usage and redraw state explicitly"
    )]
    pub(super) async fn apply_turn_stream_event(
        &mut self,
        event: StreamEvent,
        response: &mut TurnResponse,
        provider: &dyn Provider,
        call_usage: &mut jcode_provider_core::SimpleCompletionUsage,
        terminal: &mut DefaultTerminal,
        status_spinner_renderer: &mut run_shell::StatusSpinnerRenderer,
        eager_stream_redraw: bool,
    ) -> Result<StreamStep> {
        // Track activity for status display
        crate::logging::watchdog::beat("turn.stream");
        self.last_stream_activity = Some(Instant::now());

        match event {
            StreamEvent::TextDelta(text) => {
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
                    if eager_stream_redraw {
                        status_spinner_renderer.draw_full(self, terminal)?;
                    }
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
                    if eager_stream_redraw {
                        status_spinner_renderer.draw_full(self, terminal)?;
                    }
                }
            }
            StreamEvent::ToolUseStart { id, name } => {
                self.start_streamed_tool(response, id, name);
                if eager_stream_redraw {
                    status_spinner_renderer.draw_full(self, terminal)?;
                }
            }
            StreamEvent::ToolInputDelta(delta) => {
                self.broadcast_debug(crate::tui::backend::DebugEvent::ToolInput {
                    delta: delta.clone(),
                });
                response.pending_tools.input(None, &delta);
            }
            StreamEvent::ToolInputDeltaFor { id, delta } => {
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
                if self.finish_streamed_tool(response, id) && eager_stream_redraw {
                    status_spinner_renderer.draw_full(self, terminal)?;
                }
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
            StreamEvent::TokenUsage {
                input_tokens,
                output_tokens,
                cache_read_input_tokens,
                cache_creation_input_tokens,
            } => {
                call_usage.observe(
                    input_tokens,
                    output_tokens,
                    cache_read_input_tokens,
                    cache_creation_input_tokens,
                );
                let mut usage_changed = self.apply_stream_usage_input_report(
                    input_tokens,
                    cache_read_input_tokens,
                    cache_creation_input_tokens,
                );
                if let Some(output) = output_tokens {
                    self.streaming.streaming_output_tokens = output;
                    self.accumulate_streaming_output_tokens(
                        output,
                        &mut response.call_output_tokens_seen,
                    );
                    usage_changed = true;
                }
                if usage_changed {
                    self.update_compaction_usage_from_stream();
                    if let Some(context_tokens) = self.current_stream_context_tokens() {
                        self.check_context_warning(context_tokens);
                    }
                }
                self.broadcast_debug(crate::tui::backend::DebugEvent::TokenUsage {
                    input_tokens: self.streaming.streaming_input_tokens,
                    output_tokens: self.streaming.streaming_output_tokens,
                    cache_read_input_tokens: self.streaming.streaming_cache_read_tokens,
                    cache_creation_input_tokens: self.streaming.streaming_cache_creation_tokens,
                });
            }
            StreamEvent::ConnectionType { connection } => {
                self.connection_type = Some(connection);
                self.update_terminal_title();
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
                if eager_stream_redraw {
                    status_spinner_renderer.draw_full(self, terminal)?;
                }
            }
            StreamEvent::StatusDetail { detail } => {
                self.apply_status_detail(detail);
                if eager_stream_redraw {
                    status_spinner_renderer.draw_full(self, terminal)?;
                }
            }
            StreamEvent::ServiceTier { tier, requested } => {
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
                response.saw_message_end = true;
                if eager_stream_redraw {
                    status_spinner_renderer.draw_full(self, terminal)?;
                }
            }
            StreamEvent::ResolvedModel { model } => {
                call_usage.resolved_model =
                    jcode_provider_core::nonempty_response_model(Some(&model)).map(str::to_string);
            }
            StreamEvent::RetryRollback { attempt, max } => {
                // Account for any observed failed-attempt usage, then
                // clear its response model before the next attempt.
                let usage = super::super::local::finish_call_usage(self, call_usage);
                crate::telemetry::record_simple_completion_usage(
                    Some(&self.session.id),
                    &response.provider_name,
                    &response.model_at_request_start,
                    crate::telemetry::UsageSource::Agent,
                    usage,
                );
                self.mark_stream_usage_call_boundary();
                response.call_output_tokens_seen = 0;
                // Transient transport fault mid-stream; the provider is
                // replaying the request from the top. Discard the partial
                // attempt (accumulators + on-screen streaming render) so
                // the replay streams into a clean slate instead of
                // duplicating output.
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
                response.sdk_tool_results.clear();
                response.reasoning_content.clear();
                response.reasoning_signature.clear();
                response.openai_reasoning_items.clear();
                response.provider_native_items.clear();
                response.openai_native_compaction = None;
                response.saw_message_end = false;
                self.rollback_streaming_attempt();
                self.connection_phase_started = Some(Instant::now());
                self.status =
                    ProcessingStatus::Connecting(crate::message::ConnectionPhase::Retrying {
                        attempt,
                        max,
                    });
                if eager_stream_redraw {
                    status_spinner_renderer.draw_full(self, terminal)?;
                }
            }
            StreamEvent::SessionId(sid) => {
                self.provider_session_id = Some(sid);
                if response.saw_message_end {
                    return Ok(StreamStep::Finish);
                }
            }
            StreamEvent::Error { message, .. } => {
                if response.can_retry(self)
                    && let Some(reason) = crate::network_retry::classify_message(&message)
                {
                    self.wait_for_turn_network(
                        Some(reason),
                        terminal,
                        status_spinner_renderer,
                        None,
                    )
                    .await?;
                    return Ok(StreamStep::Retry);
                }
                return Err(anyhow::anyhow!("Stream error: {}", message));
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
                if eager_stream_redraw {
                    status_spinner_renderer.draw_full(self, terminal)?;
                }
            }
            StreamEvent::ThinkingSignatureDelta(signature) => {
                if response.store_reasoning_content {
                    response.reasoning_signature.push_str(&signature);
                }
            }
            StreamEvent::ThinkingDelta(thinking_text) => {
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
                if entered_thinking && eager_stream_redraw {
                    status_spinner_renderer.draw_full(self, terminal)?;
                }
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
                    response
                        .openai_reasoning_items
                        .push(ContentBlock::OpenAIReasoning {
                            id,
                            summary,
                            encrypted_content,
                            status,
                        });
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
                if eager_stream_redraw {
                    status_spinner_renderer.draw_full(self, terminal)?;
                }
            }
            StreamEvent::NativeToolCall {
                request_id,
                tool_name,
                input,
            } => {
                self.execute_native_tool_request(request_id, tool_name, input)
                    .await;
            }
        }
        Ok(StreamStep::Continue)
    }
}

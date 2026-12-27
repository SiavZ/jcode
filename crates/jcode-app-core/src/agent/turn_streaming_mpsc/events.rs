// Purpose: Apply each provider stream event in the client loop to the round state and forward reasoning, text, tool and usage events to clients.
// Invariants: Reasoning is always streamed and captured for history, and observed token counters are published live without inventing missing values.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/turn_streaming_mpsc/events.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// └── external: std [runtime]
use super::*;
use std::sync::atomic::Ordering;

impl Agent {
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn apply_client_event(
        &mut self,
        round: &mut StreamRound,
        live: &mut LiveStream,
        usage_recorder: &mut StreamUsageRecorder,
        usage: &mut AttemptUsage,
        receipts: &mut ToolReceipts,
        route: &mut RequestRoute,
        event_tx: &BatchingSender,
        api_start: Instant,
        message_ended: &mut bool,
        event: StreamEvent,
    ) -> Result<EventAction> {
        let input_tool_id = match &event {
            StreamEvent::ToolInputDeltaFor { id, .. } | StreamEvent::ToolUseEndFor { id } => {
                Some(id.clone())
            }
            _ => round.current_tool.clone(),
        };
        match event {
            StreamEvent::ThinkingStart => {
                // Reasoning tokens are counted in provider output usage even when
                // `display.show_thinking` hides the text. Let remote clients start
                // their TPS timer without forcing hidden reasoning into the transcript.
                send_turn_event(
                    event_tx,
                    ServerEvent::ConnectionPhase {
                        phase: crate::message::ConnectionPhase::Streaming.to_string(),
                    },
                );
            }
            StreamEvent::ThinkingEnd => {}
            StreamEvent::ThinkingSignatureDelta(signature) => {
                if round.store_reasoning_content {
                    round.reasoning_signature.push_str(&signature);
                }
            }
            StreamEvent::ThinkingDelta(thinking_text) => {
                // Always stream reasoning to clients. Whether to *render*
                // it is a per-client presentation choice (the TUI keys off
                // `display.reasoning_display`, the desktops off their own
                // mode); gating it here would let one shared daemon config
                // decide what every attached client is allowed to see.
                if !thinking_text.is_empty() {
                    live.reasoning_open = true;
                    send_turn_event(
                        event_tx,
                        ServerEvent::ReasoningDelta {
                            text: thinking_text.clone(),
                        },
                    );
                } else if live.hidden_activity_last.elapsed() >= std::time::Duration::from_secs(5) {
                    // An empty delta carries provider activity but no
                    // event, so a long silent thinking phase would look
                    // identical to a dead connection and the client stall
                    // guard would cancel a healthy stream (issue #451).
                    live.hidden_activity_last = Instant::now();
                    send_stream_keepalive_mpsc(event_tx.raw());
                }
                // Always capture reasoning text so it can be persisted as a
                // history-only trace, regardless of provider replay support.
                round.reasoning_content.push_str(&thinking_text);
            }
            StreamEvent::ThinkingDone { duration_secs } => {
                if live.reasoning_open {
                    live.reasoning_open = false;
                    send_turn_event(
                        event_tx,
                        ServerEvent::ReasoningDone {
                            duration_secs: Some(duration_secs),
                        },
                    );
                }
            }
            StreamEvent::TextDone => {
                send_turn_event(event_tx, ServerEvent::TextDone);
            }
            StreamEvent::TextSuffixReplace { old_text, new_text } => {
                if round.provider_native_items.replace_text_suffix(
                    &mut round.text_content,
                    &old_text,
                    &new_text,
                ) {
                    if live.inline_output_tap {
                        self.inline_tail.set_live(&round.text_content);
                        self.publish_inline_tail();
                    }
                    send_turn_event(
                        event_tx,
                        ServerEvent::TextSuffixReplace { old_text, new_text },
                    );
                }
            }
            StreamEvent::ProviderNative { provider, item } => {
                self.relay_native_item(round, live, event_tx, provider, item);
            }
            StreamEvent::TextDelta(text) => return Ok(self.relay_text(round, live, event_tx, text)),
            StreamEvent::ToolUseStart { id, name } => {
                round.ran_tools.store(true, Ordering::Relaxed);
                self.start_streamed_tool(round, live, event_tx, id, name)?
            }
            StreamEvent::ToolInputDelta(delta) | StreamEvent::ToolInputDeltaFor { delta, .. } => {
                send_turn_event(
                    event_tx,
                    ServerEvent::ToolInput {
                        id: input_tool_id.clone(),
                        delta: delta.clone(),
                    },
                );
                if let Some((_, input)) = input_tool_id
                    .as_ref()
                    .and_then(|id| round.streaming_tools.get_mut(id))
                {
                    input.push_str(&delta);
                }
            }
            StreamEvent::ToolUseEnd | StreamEvent::ToolUseEndFor { .. } => {
                if let Some((mut tool, current_tool_input)) = input_tool_id
                    .as_ref()
                    .and_then(|id| round.streaming_tools.remove(id))
                {
                    tool.input = ToolCall::parse_streamed_input_to_object(&current_tool_input);
                    tool.refresh_intent_from_input();

                    send_turn_event(
                        event_tx,
                        ServerEvent::ToolExec {
                            id: tool.id.clone(),
                            name: tool.name.clone(),
                        },
                    );

                    round.tool_calls.push(tool);
                    if round.current_tool == input_tool_id {
                        round.current_tool = None;
                    }
                }
            }
            StreamEvent::ToolUseSignatureFor { id, signature } => {
                if !signature.is_empty() {
                    if let Some((tool, _)) = round.streaming_tools.get_mut(&id) {
                        tool.thought_signature = Some(signature);
                    } else if let Some(tool) =
                        round.tool_calls.iter_mut().find(|tool| tool.id == id)
                    {
                        tool.thought_signature = Some(signature);
                    }
                }
            }
            StreamEvent::ToolUseSignature(signature) => {
                // Attach Gemini 3 thought signature to the most recent
                // tool call so it can be persisted and replayed.
                if let Some(tool) = round.tool_calls.last_mut()
                    && !signature.is_empty()
                {
                    tool.thought_signature = Some(signature);
                }
            }
            StreamEvent::ToolResult {
                tool_use_id,
                content,
                is_error,
            } => {
                if !is_error {
                    self.mirror_native_todo_write(&round.tool_calls, &tool_use_id);
                }
                let tool_name = live
                    .tool_id_to_name
                    .get(&tool_use_id)
                    .cloned()
                    .unwrap_or_else(String::new);
                send_turn_event(
                    event_tx,
                    ServerEvent::ToolDone {
                        id: tool_use_id.clone(),
                        name: tool_name,
                        output: content.clone(),
                        error: if is_error {
                            Some("Tool error".to_string())
                        } else {
                            None
                        },
                    },
                );
                round
                    .sdk_tool_results
                    .insert(tool_use_id.clone(), (content, is_error));
                self.checkpoint_receipts(
                    &mut round.text_content,
                    &mut round.tool_calls,
                    &mut round.sdk_tool_results,
                    Some(event_tx),
                )?;
                // A result whose call was never shown is not saved.
                if !round.sdk_tool_results.contains_key(&tool_use_id) {
                    round.open_work.saved(&tool_use_id);
                }
            }
            StreamEvent::GeneratedImage {
                id,
                path,
                metadata_path,
                output_format,
                revised_prompt,
            } => {
                self.relay_generated_image(
                    round,
                    event_tx,
                    id,
                    path,
                    metadata_path,
                    output_format,
                    revised_prompt,
                );
            }
            StreamEvent::CacheWriteTtls(ttls) => live.cache_write_ttls = Some(ttls),
            StreamEvent::InputIncludesCache(inclusive) => usage.observe_layout(inclusive),
            StreamEvent::MeteredCost(nanos) => usage.observe_cost(nanos),
            StreamEvent::TokenUsage {
                input_tokens,
                output_tokens,
                cache_read_input_tokens,
                cache_creation_input_tokens,
            } => {
                let accepted = usage.observe(
                    usage_recorder,
                    input_tokens,
                    output_tokens,
                    cache_read_input_tokens,
                    cache_creation_input_tokens,
                );
                // Don't hold output updates until the provider reports
                // its prompt. Use the same wire zero as the final flush,
                // never a previous request's context or session totals.
                if accepted && usage.has_output() {
                    // A model-only terminal can invalidate a progress or
                    // prior-turn account. Do not lag the usage snapshot.
                    if usage.mirror {
                        self.publish_serving_identity(event_tx, route, true);
                    }
                    let budget = self.effective_context_budget().await;
                    live.last_published_usage =
                        Some((usage.pricing(), budget, live.cache_write_ttls));
                    send_turn_event(event_tx, usage.live_event(budget, live.cache_write_ttls));
                }
            }
            StreamEvent::CacheObservation(observation) => {
                self.kv_cache_monitor.observe_wire(observation);
            }
            StreamEvent::ConnectionType { connection } => {
                let cache = self.kv_cache_monitor.note_connection(&connection);
                crate::telemetry::record_connection_type(&connection);
                self.last_connection_type = Some(connection.clone());
                send_turn_event(event_tx, ServerEvent::ConnectionType { connection, cache });
            }
            StreamEvent::SoftInterruptRelayed {
                content,
                display_role,
                client_ids,
            } => {
                let event = self.record_relayed_soft_interrupt(
                    &mut round.text_content,
                    content,
                    display_role,
                    client_ids,
                );
                send_turn_event(event_tx, event);
            }
            StreamEvent::ConnectionPhase { phase } => {
                send_turn_event(
                    event_tx,
                    ServerEvent::ConnectionPhase {
                        phase: phase.to_string(),
                    },
                );
            }
            StreamEvent::StatusDetail { detail } => {
                self.last_status_detail = Some(detail.clone());
                send_turn_event(event_tx, ServerEvent::StatusDetail { detail });
            }
            StreamEvent::ServiceTier { tier, requested } => {
                send_turn_event(
                    event_tx,
                    ServerEvent::ServiceTierReported { requested, tier },
                );
            }
            StreamEvent::ServingAccount { .. } => {
                // A hosted turn can span hours and many inferences. The
                // provider applied the receipt before yielding this item.
                // Do not wait for MessageEnd or change the requested pin.
                // A future/opaque model id cannot identify the provider.
                // Supply its family before the account so the router can
                // mark the right row even on a legacy gateway.
                let selected = self.provider.model();
                if jcode_provider_core::core_provider_for_model(&selected).is_none()
                    && let Some(family) = self.provider.serving_provider()
                {
                    send_turn_event(
                        event_tx,
                        ServerEvent::UpstreamProvider {
                            provider: family,
                            auth_method: None,
                            model: Some(
                                self.provider
                                    .serving_model()
                                    .unwrap_or_else(|| selected.clone()),
                            ),
                        },
                    );
                }
                self.publish_serving_identity(event_tx, route, false);
            }
            StreamEvent::ServingRoute { ref model, .. }
            | StreamEvent::ResolvedModel { ref model } => {
                if let StreamEvent::ServingRoute { auth_method, .. } = event {
                    live.serving_auth = Some(auth_method);
                }
                // Only a provider's response model can refine usage.
                // The accepted request is for display, never a pin.
                if let Some(model) = jcode_provider_core::display_response_model(model) {
                    send_turn_event(
                        event_tx,
                        ServerEvent::UpstreamProvider {
                            provider: self
                                .provider
                                .serving_provider()
                                .unwrap_or_else(|| self.provider.display_name()),
                            model: Some(model.to_owned()),
                            auth_method: live.serving_auth,
                        },
                    );
                }
                if let StreamEvent::ResolvedModel { model } = event {
                    usage_recorder.resolve_model(model);
                }
            }
            StreamEvent::RetryRollback { attempt, max } => {
                // Preserve reported usage from the failed attempt, but
                // never let its model, counters or cost bleed into the retry.
                usage_recorder.finish();
                usage.rollback();

                self.rollback_client_output(round, live, event_tx, api_start, attempt, max);
            }
            StreamEvent::MessageEnd {
                stop_reason: reason,
            } => {
                round.saw_message_end = true;
                if live.inline_output_tap {
                    // Fold the finished text into the rolling tail so
                    // it survives the next turn/continuation.
                    self.inline_tail.set_live(&round.text_content);
                    self.inline_tail.commit_live();
                }
                // Close any still-open reasoning region (e.g. a reasoning-only
                // step) so the client flushes its live partial line.
                if live.reasoning_open {
                    live.reasoning_open = false;
                    send_turn_event(
                        event_tx,
                        ServerEvent::ReasoningDone {
                            duration_secs: None,
                        },
                    );
                }
                if reason.is_some() {
                    round.stop_reason = reason;
                }
                // Only a turn whose every response was a deliberate
                // empty reply did no work; a quiet wake drained after
                // a real reply must not hide that reply.
                self.last_turn_no_reply = round.stop_reason.as_deref()
                    == Some(jcode_message_types::NO_REPLY_STOP_REASON)
                    && (!*message_ended || self.last_turn_no_reply);
                *message_ended = true;
                send_turn_event(
                    event_tx,
                    ServerEvent::MessageEnd {
                        stop_reason: round.stop_reason.clone(),
                    },
                );
                send_turn_event(
                    event_tx,
                    ServerEvent::StatusDetail {
                        detail: crate::protocol::turn_step_detail(
                            "waiting for provider to close stream",
                        ),
                    },
                );
            }
            StreamEvent::SessionId(sid) => {
                // This is the *provider's* session id (Gemini/Claude
                // CLI/Grok resume handle). It must never be forwarded
                // as `ServerEvent::SessionId`: the client treats that
                // event as the jcode session id and rebinds
                // `remote_session_id` to it, so the next reload or
                // reconnect resumes a session that does not exist and
                // the user lands in an empty new session while the
                // real transcript sits untouched on disk.
                self.provider_session_id = Some(sid.clone());
                self.session.provider_session_id = Some(sid);
            }
            StreamEvent::OpenAIReasoning {
                id,
                summary,
                encrypted_content,
                status,
            } => {
                if round.store_reasoning_content && !live.relays_remote {
                    round.provider_native_items.push_openai_reasoning(
                        round.text_content.len(),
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
                    round.openai_native_compaction.get_or_insert((
                        encrypted_content,
                        self.session.messages.len(),
                        pre_tokens,
                        trigger,
                    ));
                } else {
                    // A provider that compacts its own transcript (Claude Code) has
                    // nothing for jcode to apply; tell clients it happened.
                    send_turn_event(
                        event_tx,
                        ServerEvent::Compaction {
                            trigger,
                            pre_tokens,
                            post_tokens: None,
                            tokens_saved: None,
                            duration_ms: None,
                            messages_dropped: None,
                            messages_compacted: None,
                            summary_chars: None,
                            active_messages: None,
                        },
                    );
                }
            }
            StreamEvent::NativeToolCall {
                request_id,
                tool_name,
                input,
            } => {
                anyhow::ensure!(
                    !round.streaming_tools.contains_key(&request_id)
                        && !round.tool_calls.iter().any(|tc| tc.id == request_id),
                    "{}: native call duplicates a drafted tool",
                    crate::network_retry::INFERENCE_NO_REPLAY
                );
                self.run_native_callback(receipts, request_id, tool_name, input)
                    .await?;
            }
            StreamEvent::UpstreamProvider { provider } => {
                self.last_upstream_provider = Some(provider.clone());
                send_turn_event(
                    event_tx,
                    ServerEvent::UpstreamProvider {
                        provider,
                        model: None,
                        auth_method: None,
                    },
                );
            }

            // prepare_stream_item normalizes both error representations.
            StreamEvent::Error {
                message,
                retry_after_secs,
            } => return Ok(EventAction::Error(message, retry_after_secs)),
        }
        Ok(EventAction::Next)
    }
}

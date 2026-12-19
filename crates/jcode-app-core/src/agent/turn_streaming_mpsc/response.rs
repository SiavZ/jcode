// Purpose: Finish a client provider round by publishing usage, storing the assistant message, announcing native compaction and choosing the next action.
// Invariants: Unanswered tool_use blocks never remain in history, and guardrail notices appear only for finished, uncancelled empty responses.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/turn_streaming_mpsc/response.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session_metrics.rs
// ├── crates/jcode-base/src/session_telemetry.rs
// └── crates/jcode-telemetry-core/src/lib.rs
use super::*;
pub(super) enum ResponseAction {
    Complete,
    Continue,
    Tools(Option<String>),
}

impl Agent {
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn finish_client_response(
        &mut self,
        round: &mut StreamRound,
        live: &mut LiveStream,
        event_tx: &BatchingSender,
        api_start: Instant,
        usage_turn_id: &str,
        prompt_has_recent_tool_result: bool,
        retries: &mut ContinuationCounts,
    ) -> Result<ResponseAction> {
        let api_elapsed = api_start.elapsed();
        logging::info(&format!(
            "API call complete in {:.2}s (input={} output={} cache_read={} cache_write={})",
            api_elapsed.as_secs_f64(),
            round.usage_input.unwrap_or(0),
            round.usage_output.unwrap_or(0),
            round.usage_cache_read.unwrap_or(0),
            round.usage_cache_creation.unwrap_or(0),
        ));
        log_agent_provider_stream_lifecycle(
            logging::LogLevel::Info,
            self,
            "stream_complete",
            api_start,
            vec![
                ("mode", "mpsc".to_string()),
                ("saw_message_end", round.saw_message_end.to_string()),
                (
                    "stop_reason",
                    round
                        .stop_reason
                        .clone()
                        .unwrap_or_else(|| "none".to_string()),
                ),
                ("input_tokens", round.usage_input.unwrap_or(0).to_string()),
                ("output_tokens", round.usage_output.unwrap_or(0).to_string()),
                (
                    "cache_read",
                    round.usage_cache_read.unwrap_or(0).to_string(),
                ),
                (
                    "cache_write",
                    round.usage_cache_creation.unwrap_or(0).to_string(),
                ),
            ],
        );

        if round.usage_input.is_some()
            || round.usage_output.is_some()
            || round.usage_cache_read.is_some()
            || round.usage_cache_creation.is_some()
        {
            crate::telemetry::record_token_usage(
                round.usage_input.unwrap_or(0),
                round.usage_output.unwrap_or(0),
                round.usage_cache_read,
                round.usage_cache_creation,
            );

            let input = round.usage_input.unwrap_or(0);
            let output = round.usage_output.unwrap_or(0);
            let total = self
                .effective_context_tokens_from_usage(
                    input,
                    round.usage_cache_read,
                    round.usage_cache_creation,
                )
                .saturating_add(output);
            crate::session_metrics::record_token_usage(&self.session.id, total, output);
            if round.usage_input.is_some() {
                crate::session_telemetry::save_context(
                    &self.session,
                    total.saturating_sub(output),
                    Some(self.effective_context_budget().await),
                    self.provider.name(),
                    self.provider.active_resolved_credential(),
                    self.provider.serving_oauth_account_label(),
                );
            }
        }

        if round.usage_input.is_some()
            || round.usage_output.is_some()
            || round.usage_cache_read.is_some()
            || round.usage_cache_creation.is_some()
        {
            // Complete snapshots were already published live. Only flush here
            // for providers that never supplied both required counters.
            if round.usage_input.is_none() || round.usage_output.is_none() {
                send_turn_event(
                    event_tx,
                    ServerEvent::TokenUsage {
                        input: round.usage_input.unwrap_or(0),
                        output: round.usage_output.unwrap_or(0),
                        cache_read_input: round.usage_cache_read,
                        cache_creation_input: round.usage_cache_creation,
                        effective_budget: Some(self.effective_context_budget().await),
                    },
                );
            }
            // Native compaction is applied and announced below, after
            // usage. Attribute this response's cache refresh now using
            // evidence from the completed stream, not the later event or
            // a heuristic based on a smaller prompt. RetryRollback clears
            // this item, so discarded attempts cannot explain a real miss.
            if round.openai_native_compaction.is_some() {
                self.kv_cache_monitor.note_provider_compaction();
            }
            if let Some(miss) = self.finish_kv_cache_monitor_request(
                round.usage_input.unwrap_or(0),
                round.usage_cache_read,
                round.usage_cache_creation,
            ) {
                send_turn_event(event_tx, miss);
            }
        }

        // Store usage for debug queries
        self.last_usage = TokenUsage {
            input_tokens: round.usage_input.unwrap_or(0),
            output_tokens: round.usage_output.unwrap_or(0),
            cache_read_input_tokens: round.usage_cache_read,
            cache_creation_input_tokens: round.usage_cache_creation,
        };

        if live.relays_remote {
            self.record_relayed_rounds(
                &mut round.text_content,
                &mut round.tool_calls,
                &mut round.sdk_tool_results,
                &mut live.relayed_rounds,
            );
        }

        // Add assistant message to history
        let mut content_blocks = Vec::new();
        if !round.provider_native_items.is_empty() {
            content_blocks.extend(round.provider_native_items.interleave(&round.text_content));
        } else if !round.text_content.is_empty() {
            content_blocks.push(ContentBlock::Text {
                text: round.text_content.clone(),
                cache_control: None,
            });
        }
        // Completed remote rounds were stored above. Any tool_use still
        // here has no result and would corrupt the next turn's history.
        if self.provider.relays_remote_agent_activity() {
            round.tool_calls.clear();
        } else {
            crate::message::push_reasoning_blocks(
                &mut content_blocks,
                &round.provider_name,
                &round.reasoning_content,
                Some(&round.reasoning_signature),
                round.store_reasoning_content,
            );
            if round.store_reasoning_content {
                content_blocks.extend(round.openai_reasoning_items.iter().cloned());
            }
        }
        for tc in &round.tool_calls {
            content_blocks.push(tc.to_tool_use_block());
        }

        let assistant_message_id = if !content_blocks.is_empty() {
            crate::telemetry::record_assistant_response();
            let token_usage = Some(crate::session::StoredTokenUsage {
                prompt_tokens: Some(self.effective_context_tokens_from_usage(
                    self.last_usage.input_tokens,
                    self.last_usage.cache_read_input_tokens,
                    self.last_usage.cache_creation_input_tokens,
                )),
                input_tokens: self.last_usage.input_tokens,
                output_tokens: self.last_usage.output_tokens,
                cache_read_input_tokens: self.last_usage.cache_read_input_tokens,
                cache_creation_input_tokens: self.last_usage.cache_creation_input_tokens,
                request_elapsed_ms: Some(api_elapsed.as_millis() as u64),
            });
            let message_id =
                self.add_message_ext(Role::Assistant, content_blocks, None, token_usage);
            self.push_embedding_snapshot_if_semantic(&round.text_content);
            self.session.save()?;
            self.record_model_turn_usage(usage_turn_id);
            Some(message_id)
        } else {
            None
        };

        if let Some((encrypted_content, compacted_count, native_pre_tokens, native_trigger)) =
            round.openai_native_compaction.take()
        {
            let (estimated_pre_tokens, estimated_post_tokens) =
                self.apply_openai_native_compaction(encrypted_content, compacted_count)?;
            // Native OpenAI compaction is applied after the provider stream,
            // so `messages_for_provider()` did not have an event to emit at
            // the top of this iteration. Notify clients now, before any
            // tool-driven continuation can enqueue its next KvCacheRequest.
            // The FIFO event ordering lets the TUI invalidate its old
            // append-only baseline before seeing the compacted signature.
            //
            // Prefer a provider-supplied pre-compaction count. Otherwise use
            // jcode's own context estimate, never the response's input usage,
            // which is not the pre-compaction context size (#1178).
            let pre_tokens = native_pre_tokens.or(estimated_pre_tokens);
            let post_tokens = estimated_post_tokens;
            send_turn_event(
                event_tx,
                ServerEvent::Compaction {
                    trigger: native_trigger,
                    pre_tokens,
                    post_tokens,
                    tokens_saved: pre_tokens
                        .zip(post_tokens)
                        .map(|(pre, post)| pre.saturating_sub(post)),
                    duration_ms: None,
                    messages_dropped: None,
                    messages_compacted: Some(compacted_count),
                    summary_chars: None,
                    active_messages: None,
                },
            );
        }

        // The official agent already completed its own task/tool loop. Never
        // synthesize inference continuations or execute its tools in Jcode.
        if self.provider.owns_agent_loop() {
            return Ok(ResponseAction::Complete);
        }

        // If stop_reason indicates truncation (e.g. max_tokens), discard tool calls
        // with null/empty inputs since they were likely truncated mid-generation.
        self.filter_truncated_tool_calls(
            round.stop_reason.as_deref(),
            &mut round.tool_calls,
            assistant_message_id.as_ref(),
        );

        if round.tool_calls.is_empty() && !round.generated_image_contexts.is_empty() {
            for blocks in round.generated_image_contexts.drain(..) {
                self.add_message(Role::User, blocks);
            }
            self.session.save()?;
            logging::info("Continuing turn so model can inspect generated image visual context");
            return Ok(ResponseAction::Continue);
        }

        // If no tool calls, check for soft interrupt or exit
        // NOTE: We only inject here (Point B) when there are no tools.
        // Injecting before tool_results would break the API requirement that
        // tool_use must be immediately followed by tool_result.
        if round.tool_calls.is_empty() {
            if round.saw_message_end
                && !self.is_graceful_shutdown()
                && self.maybe_reconsider_fable_guardrail(
                    round.stop_reason.as_deref(),
                    &mut retries.fable_guardrail_reconsiderations,
                )?
            {
                return Ok(ResponseAction::Continue);
            }
            // Retry transient empty responses (dropped/empty upstream
            // streams) before surfacing anything, matching the
            // non-streaming loop's recovery behavior (issue #672).
            if round.saw_message_end
                && !self.is_graceful_shutdown()
                && self.maybe_retry_streaming_empty_post_tool_response(
                    round.text_content.trim().is_empty(),
                    prompt_has_recent_tool_result,
                    round.stop_reason.as_deref(),
                    &mut retries.empty_post_tool_continuations,
                )?
            {
                return Ok(ResponseAction::Continue);
            }
            match self.handle_streaming_no_tool_calls(
                round.stop_reason.as_deref(),
                &mut retries.incomplete_continuations,
            )? {
                NoToolCallOutcome::Break => {
                    if round.saw_message_end
                        && !self.is_graceful_shutdown()
                        && let Some(event) = incomplete_turn_stop(round.stop_reason.as_deref())
                    {
                        send_turn_event(event_tx, event);
                    }
                    // Surface silent guardrail/refusal stops: the provider
                    // ended the turn with no visible output (e.g. Anthropic
                    // stop_reason "refusal", or a reasoning-only response).
                    // Only when the provider actually finished the message
                    // (saw_message_end) and the user did not cancel, so
                    // interrupted turns never show a spurious notice.
                    if round.saw_message_end
                        && !self.is_graceful_shutdown()
                        && let Some(notice) = Self::provider_guardrail_notice(
                            round.stop_reason.as_deref(),
                            round.text_content.trim().is_empty(),
                            !round.reasoning_content.trim().is_empty(),
                        )
                    {
                        logging::warn(&format!(
                            "{}: turn ended with no visible output (stop_reason={:?}, reasoning_chars={})",
                            Self::empty_turn_log_event(round.stop_reason.as_deref()),
                            round.stop_reason,
                            round.reasoning_content.len()
                        ));
                        send_turn_event(
                            event_tx,
                            ServerEvent::ProviderGuardrail {
                                stop_reason: round.stop_reason.clone(),
                                message: notice,
                            },
                        );
                    }
                    return Ok(ResponseAction::Complete);
                }
                NoToolCallOutcome::ContinueWithoutEvent => return Ok(ResponseAction::Continue),
                NoToolCallOutcome::ContinueWithSoftInterrupt { injected, point } => {
                    for event in Self::build_soft_interrupt_events(injected, point, None) {
                        send_turn_event(event_tx, event);
                    }
                    return Ok(ResponseAction::Continue);
                }
            }
        }

        // If graceful shutdown was signaled during streaming and we have tool calls,
        // we need to provide tool results for them (API requires tool_use -> tool_result)
        // then exit cleanly
        if self.is_graceful_shutdown() {
            logging::info(&format!(
                "Graceful shutdown - skipping {} tool call(s)",
                round.tool_calls.len()
            ));
            for tc in &round.tool_calls {
                self.add_message(
                    Role::User,
                    vec![ContentBlock::ToolResult {
                        tool_use_id: tc.id.clone(),
                        content: "[Skipped - server reloading]".to_string(),
                        is_error: Some(true),
                    }],
                );
            }
            self.session.save()?;
            return Ok(ResponseAction::Complete);
        }

        logging::info(&format!(
            "Turn has {} tool calls to execute",
            round.tool_calls.len()
        ));

        if self.provider.handles_tools_internally() {
            self.add_provider_tool_results(&round.tool_calls, &mut round.sdk_tool_results);
            round
                .tool_calls
                .retain(|tc| JCODE_NATIVE_TOOLS.contains(&tc.name.as_str()));
            if round.tool_calls.is_empty() {
                // === INJECTION POINT D: After provider-handled tools, before next API call ===
                let injected = self.inject_soft_interrupts();
                if !injected.is_empty() {
                    for event in Self::build_soft_interrupt_events(injected, "D", None) {
                        send_turn_event(event_tx, event);
                    }
                    // Don't break - continue loop to process injected message
                    return Ok(ResponseAction::Continue);
                }
                return Ok(ResponseAction::Complete);
            }
        }

        Ok(ResponseAction::Tools(assistant_message_id))
    }
}

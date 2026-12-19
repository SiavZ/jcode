// Purpose: Finish a blocking provider round by recording usage, storing the assistant message and deciding whether to stop, continue or run tools.
// Invariants: Whitespace-only answers are not stored as visible output, truncated tool calls are dropped, and silent guardrail stops are surfaced.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/turn_loops/response.rs
// ├── crates/jcode-app-core/src/agent/turn_loops.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session_metrics.rs
// ├── crates/jcode-base/src/session_telemetry.rs
// ├── crates/jcode-core/src/lib.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// └── external: std [runtime]
use super::*;
use crate::{terminal_print as print, terminal_println as println};
pub(super) enum BlockingOutcome {
    Complete(String),
    Continue,
    Tools(Option<String>),
}
#[derive(Default)]
pub(super) struct ToolNudges {
    pub(super) sequential_single_tool_rounds: u32,
    pub(super) batch_nudge_pending: bool,
    pub(super) turn_tool_calls: usize,
    pub(super) todo_nudge_sent: bool,
}

impl Agent {
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn finish_blocking_response(
        &mut self,
        round: &mut StreamRound,
        api_start: Instant,
        usage_turn_id: &str,
        prompt_has_recent_tool_result: bool,
        retries: &mut ContinuationCounts,
        answered_before_interrupt: &mut Vec<String>,
        print_output: bool,
    ) -> Result<BlockingOutcome> {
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
                ("mode", "blocking".to_string()),
                ("saw_message_end", round.saw_message_end.to_string()),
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
            let output = round.usage_output.unwrap_or(0);
            let total = self
                .effective_context_tokens_from_usage(
                    round.usage_input.unwrap_or(0),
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

        if print_output
            && (round.usage_input.is_some()
                || round.usage_output.is_some()
                || round.usage_cache_read.is_some()
                || round.usage_cache_creation.is_some())
        {
            let input = round.usage_input.unwrap_or(0);
            let output = round.usage_output.unwrap_or(0);
            let cache_read = round.usage_cache_read.unwrap_or(0);
            let cache_creation = round.usage_cache_creation.unwrap_or(0);
            let cache_str =
                if round.usage_cache_read.is_some() || round.usage_cache_creation.is_some() {
                    format!(
                        " cache_read: {} cache_write: {}",
                        cache_read, cache_creation
                    )
                } else {
                    String::new()
                };
            print!(
                "\n[Tokens] upload: {} download: {}{}\n",
                input, output, cache_str
            );
            io::stdout().flush()?;
        }

        // Store usage for debug queries
        self.last_usage = TokenUsage {
            input_tokens: round.usage_input.unwrap_or(0),
            output_tokens: round.usage_output.unwrap_or(0),
            cache_read_input_tokens: round.usage_cache_read,
            cache_creation_input_tokens: round.usage_cache_creation,
        };

        let visible_text_is_empty = round.text_content.trim().is_empty();

        // Add assistant message to history. Avoid persisting whitespace-only text as a
        // successful visible answer: some OpenRouter/Kimi tool continuations can finish
        // cleanly with only spaces despite non-zero output tokens. Persisting that makes the
        // UI look like the agent stopped after tools with no explanation.
        let mut content_blocks = Vec::new();
        if !round.provider_native_items.is_empty() {
            content_blocks.extend(round.provider_native_items.interleave(&round.text_content));
        } else if !round.text_content.is_empty() && !visible_text_is_empty {
            content_blocks.push(ContentBlock::Text {
                text: round.text_content.clone(),
                cache_control: None,
            });
        }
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

        if let Some((encrypted_content, compacted_count, ..)) =
            round.openai_native_compaction.take()
        {
            self.apply_openai_native_compaction(encrypted_content, compacted_count)?;
        }

        if self.provider.owns_agent_loop() {
            return Ok(BlockingOutcome::Complete(std::mem::take(
                &mut round.text_content,
            )));
        }

        // If stop_reason indicates truncation (e.g. max_tokens), discard tool calls
        // with null/empty inputs since they were likely truncated mid-generation.
        // This prevents executing broken tool calls and instead requests a continuation.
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
            return Ok(BlockingOutcome::Continue);
        }

        // If no tool calls, we're done
        if round.tool_calls.is_empty() {
            if self.maybe_reconsider_fable_guardrail(
                round.stop_reason.as_deref(),
                &mut retries.fable_guardrail_reconsiderations,
            )? {
                return Ok(BlockingOutcome::Continue);
            }
            if self.maybe_continue_empty_post_tool_response(
                visible_text_is_empty,
                prompt_has_recent_tool_result,
                round.stop_reason.as_deref(),
                &mut retries.empty_post_tool_continuations,
            )? {
                return Ok(BlockingOutcome::Continue);
            }
            if self.maybe_continue_incomplete_response(
                round.stop_reason.as_deref(),
                &mut retries.incomplete_continuations,
            )? {
                return Ok(BlockingOutcome::Continue);
            }
            // Surface silent guardrail/refusal stops instead of returning
            // an empty final answer with no explanation.
            if let Some(notice) = Self::provider_guardrail_notice(
                round.stop_reason.as_deref(),
                visible_text_is_empty,
                !round.reasoning_content.trim().is_empty(),
            ) {
                logging::warn(&format!(
                    "{}: turn ended with no visible output (stop_reason={:?})",
                    Self::empty_turn_log_event(round.stop_reason.as_deref()),
                    round.stop_reason
                ));
                if print_output {
                    println!("\n[provider guardrail] {}", notice);
                }
                if round.text_content.trim().is_empty() {
                    round.text_content = format!("[provider guardrail] {}", notice);
                }
            }
            // A completion that arrived during the final response would be
            // lost when a one-shot run exits; answer it in this turn.
            let injected = self.inject_soft_interrupts();
            if !injected.is_empty() {
                logging::info(&format!(
                    "Soft interrupt arrived with the final response; continuing headless turn ({} message(s))",
                    injected.len()
                ));
                if !round.text_content.trim().is_empty() {
                    answered_before_interrupt.push(std::mem::take(&mut round.text_content));
                }
                if print_output {
                    println!();
                }
                return Ok(BlockingOutcome::Continue);
            }
            logging::info("Turn complete - no tool calls, returning");
            if print_output {
                println!();
            }
            answered_before_interrupt.push(std::mem::take(&mut round.text_content));
            answered_before_interrupt.retain(|text| !text.trim().is_empty());
            return Ok(BlockingOutcome::Complete(
                answered_before_interrupt.join("\n\n"),
            ));
        }

        logging::info(&format!(
            "Turn has {} tool calls to execute",
            round.tool_calls.len()
        ));

        // If provider handles tools internally (like Claude Code CLI), only run native tools locally
        if self.provider.handles_tools_internally() {
            self.add_provider_tool_results(&round.tool_calls, &mut round.sdk_tool_results);
            round
                .tool_calls
                .retain(|tc| JCODE_NATIVE_TOOLS.contains(&tc.name.as_str()));
            if round.tool_calls.is_empty() {
                if !round.generated_image_contexts.is_empty() {
                    for blocks in round.generated_image_contexts.drain(..) {
                        self.add_message(Role::User, blocks);
                    }
                    self.session.save()?;
                    logging::info(
                        "Continuing turn so model can inspect generated image visual context",
                    );
                    return Ok(BlockingOutcome::Continue);
                }
                logging::info("Provider handles tools internally - task complete");
                return Ok(BlockingOutcome::Complete(String::new()));
            }
            logging::info("Provider handles tools internally - executing native tools locally");
        }

        Ok(BlockingOutcome::Tools(assistant_message_id))
    }
}

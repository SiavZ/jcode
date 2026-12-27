// Purpose: Apply each provider stream event in the blocking loop to the round state and print text, reasoning and tool progress to stdout.
// Invariants: Retry rollbacks discard the partial attempt and keep reported usage, and reasoning text is always captured for history.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/turn_loops/events.rs
// ├── crates/jcode-app-core/src/agent/turn_loops.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/util.rs
// ├── crates/jcode-core/src/lib.rs
// ├── crates/jcode-message-types/src/provider_native.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── external: serde_json [runtime]
// └── external: std [runtime]
use super::*;
use crate::{terminal_eprintln as eprintln, terminal_print as print, terminal_println as println};

impl Agent {
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn apply_blocking_event(
        &mut self,
        round: &mut StreamRound,
        usage_recorder: &mut StreamUsageRecorder,
        usage: &mut AttemptUsage,
        receipts: &mut ToolReceipts,
        status: Option<&crate::server::CaptureStatus>,
        preview_shown: &mut bool,
        thinking_start: &mut Option<Instant>,
        event: StreamEvent,
        print_output: bool,
        trace: bool,
    ) -> Result<EventAction> {
        let input_tool_id = match &event {
            StreamEvent::ToolInputDeltaFor { id, .. } | StreamEvent::ToolUseEndFor { id } => {
                Some(id.clone())
            }
            _ => round.current_tool.clone(),
        };
        match event {
            StreamEvent::ThinkingStart => {
                // Track start but don't print - wait for ThinkingDone
                *thinking_start = Some(Instant::now());
            }
            StreamEvent::ThinkingDelta(thinking_text) => {
                // Display reasoning content only if enabled
                if print_output && crate::config::config().display.show_thinking {
                    crate::terminal_println!("💭 {}", thinking_text);
                }
                // Always capture reasoning text so it can be persisted as a
                // history-only trace, regardless of provider replay support.
                round.reasoning_content.push_str(&thinking_text);
            }
            StreamEvent::ThinkingSignatureDelta(signature) => {
                if round.store_reasoning_content {
                    round.reasoning_signature.push_str(&signature);
                }
            }
            StreamEvent::ThinkingEnd => {
                // Don't print here - ThinkingDone has accurate timing
                *thinking_start = None;
            }
            StreamEvent::ThinkingDone { duration_secs } => {
                // Bridge provides accurate wall-clock timing
                if print_output {
                    println!("Thought for {:.1}s\n", duration_secs);
                }
            }
            StreamEvent::TextDelta(text) => {
                if print_output {
                    crate::terminal_print!("{}", text);
                    io::stdout().flush()?;
                }
                round.text_content.push_str(&text);
            }
            StreamEvent::TextSuffixReplace { old_text, new_text } => {
                if round.provider_native_items.replace_text_suffix(
                    &mut round.text_content,
                    &old_text,
                    &new_text,
                ) && print_output
                {
                    // Plain stdout cannot retract already printed deltas.
                    // Still surface the real source links to CLI users.
                    crate::terminal_print!("\n{}", new_text);
                    io::stdout().flush()?;
                }
            }
            StreamEvent::ToolUseStart { id, name } => {
                if round
                    .streaming_tools
                    .get(&id)
                    .is_some_and(|(tc, _)| tc.name == name)
                {
                    return Ok(EventAction::Next);
                }
                anyhow::ensure!(
                    !round.streaming_tools.contains_key(&id)
                        && !round.tool_calls.iter().any(|tool: &ToolCall| tool.id == id),
                    "{}: duplicate tool ID",
                    crate::network_retry::INFERENCE_NO_REPLAY
                );
                if trace {
                    eprintln!("\n[trace] tool_use_start name={} id={}", name, id);
                }
                if print_output {
                    print!("\n[{}] ", name);
                    io::stdout().flush()?;
                }
                round.current_tool = Some(id.clone());
                round.streaming_tools.entry(id.clone()).or_insert_with(|| {
                    (
                        ToolCall {
                            id,
                            name,
                            input: serde_json::Value::Null,
                            intent: None,
                            thought_signature: None,
                        },
                        String::new(),
                    )
                });
            }
            StreamEvent::ToolInputDelta(delta) | StreamEvent::ToolInputDeltaFor { delta, .. } => {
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
                    // Parse the accumulated JSON
                    let tool_input = ToolCall::parse_streamed_input_to_object(&current_tool_input);
                    tool.input = tool_input.clone();
                    tool.intent = ToolCall::intent_from_input(&tool_input);

                    if trace {
                        if current_tool_input.trim().is_empty() {
                            eprintln!("[trace] tool_input {} (empty)", tool.name);
                        } else if tool_input == serde_json::Value::Null {
                            eprintln!(
                                "[trace] tool_input {} (raw) {}",
                                tool.name, current_tool_input
                            );
                        } else {
                            let pretty = serde_json::to_string_pretty(&tool_input)
                                .unwrap_or_else(|_| tool_input.to_string());
                            eprintln!("[trace] tool_input {} {}", tool.name, pretty);
                        }
                    }

                    if print_output {
                        // Show brief tool info
                        print_tool_summary(&tool);
                    }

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
                // SDK already executed this tool, store the result
                if trace {
                    eprintln!(
                        "[trace] sdk_tool_result id={} is_error={} content_len={}",
                        tool_use_id,
                        is_error,
                        content.len()
                    );
                }
                round
                    .sdk_tool_results
                    .insert(tool_use_id, (content, is_error));
                self.checkpoint_receipts(
                    &mut round.text_content,
                    &mut round.tool_calls,
                    &mut round.sdk_tool_results,
                    None,
                )?;
            }
            StreamEvent::GeneratedImage {
                id,
                path,
                metadata_path,
                output_format,
                revised_prompt,
            } => {
                if trace {
                    eprintln!(
                        "[trace] generated_image id={} format={} path={} metadata={}",
                        id,
                        output_format,
                        path,
                        metadata_path.as_deref().unwrap_or("none")
                    );
                }
                if print_output {
                    let summary = crate::message::generated_image_summary(
                        &path,
                        metadata_path.as_deref(),
                        &output_format,
                        revised_prompt.as_deref(),
                    );
                    eprintln!(
                        "\n[{}] {}",
                        crate::message::GENERATED_IMAGE_TOOL_NAME,
                        summary
                    );
                }
                if self.provider.supports_image_input() {
                    if let Some(blocks) = crate::message::generated_image_visual_context_blocks(
                        &path,
                        metadata_path.as_deref(),
                        &output_format,
                        revised_prompt.as_deref(),
                    ) {
                        round.generated_image_contexts.push(blocks);
                    } else {
                        crate::logging::warn(&format!(
                            "Generated image was not attached as visual context: {}",
                            path
                        ));
                    }
                }
            }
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
                if accepted && let Some(status) = status {
                    let [input, output, ..] = usage.counters();
                    status.usage(
                        usage.prompt_tokens.or(input),
                        output,
                        usage.pricing() == Some(crate::protocol::UsagePricingStatus::Partial),
                        usage.mirror,
                    );
                }
                if accepted && trace {
                    let [input, output, read, write] = usage.counter_labels();
                    eprintln!(
                        "[trace] token_usage input={input} output={output} cache_read={read} cache_write={write}"
                    );
                }
            }
            StreamEvent::ConnectionType { connection } => {
                if trace {
                    eprintln!("[trace] connection_type={}", connection);
                }
                crate::telemetry::record_connection_type(&connection);
                self.last_connection_type = Some(connection);
            }
            StreamEvent::SoftInterruptRelayed {
                content,
                display_role,
                client_ids,
            } => {
                let before = round.text_content.clone();
                let event = self.record_relayed_soft_interrupt(
                    &mut round.text_content,
                    content,
                    display_role,
                    client_ids,
                );
                if round.text_content.is_empty() {
                    round.answered_before_steer.push(before);
                }
                if print_output
                    && let ServerEvent::SoftInterruptInjected {
                        content,
                        display_role: Some(role),
                        ..
                    } = event
                    && role == "system"
                    && let Some(summary) = crate::todo::auto_poke_display_summary(&content)
                {
                    eprintln!("{summary}");
                }
            }
            StreamEvent::ConnectionPhase { phase } => {
                if trace {
                    eprintln!("[trace] connection_phase={}", phase);
                }
            }
            StreamEvent::StatusDetail { detail } => {
                if print_output && !*preview_shown && detail == crate::message::video::PREVIEW {
                    eprintln!("{detail}");
                    *preview_shown = true;
                }
                if trace {
                    eprintln!("[trace] status_detail={}", detail);
                }
                self.last_status_detail = Some(detail);
            }
            // The provider already applied the serving identity. The
            // non-interactive loop has no attached header to refresh.
            StreamEvent::CacheObservation(_)
            | StreamEvent::CacheWriteTtls(_)
            | StreamEvent::ServingAccount { .. }
            | StreamEvent::ServingRoute { .. } => {}
            StreamEvent::ServiceTier { tier, .. } => {
                if trace {
                    eprintln!("[trace] provider_service_tier={tier}");
                }
            }
            StreamEvent::ResolvedModel { model } => {
                usage_recorder.resolve_model(model);
            }
            StreamEvent::RetryRollback { attempt, max } => {
                // Preserve reported usage from the failed attempt, but
                // never let its model, counters or cost bleed into the retry.
                usage_recorder.finish();
                usage.rollback();
                // Transient transport fault mid-stream; the provider is
                // replaying the request. Discard this attempt's partial
                // output so the replay doesn't duplicate it in history.
                logging::warn(&format!(
                    "Mid-stream retry rollback (attempt {}/{}): discarding partial output ({} text chars, {} tool calls)",
                    attempt,
                    max,
                    round.text_content.len(),
                    round.tool_calls.len(),
                ));
                if print_output && !round.text_content.is_empty() {
                    // Already-printed text can't be unprinted on a plain
                    // stdout stream; mark the discontinuity instead.
                    println!("\n[connection interrupted, retrying response from the top]");
                    io::stdout().flush()?;
                }
                round.rollback();
            }
            StreamEvent::ProviderNative { provider, item } => {
                if print_output
                    && let Some(display) =
                        jcode_message_types::provider_native::provider_native_display(
                            &provider, &item,
                        )
                {
                    match display.output {
                        None => print!("\n[{}] ", display.name),
                        Some(output) => println!(
                            "\n[{}] {}",
                            display.name,
                            crate::util::truncate_str(&output, 200)
                        ),
                    }
                    io::stdout().flush()?;
                }
                round
                    .provider_native_items
                    .push(round.text_content.len(), provider, item);
            }
            StreamEvent::TextDone => {}
            StreamEvent::MessageEnd {
                stop_reason: reason,
            } => {
                round.saw_message_end = true;
                if reason.is_some() {
                    round.stop_reason = reason;
                }
                // A provider may still send accounting and tool receipts.
            }
            StreamEvent::SessionId(sid) => {
                if trace {
                    eprintln!("[trace] session_id {}", sid);
                }
                self.provider_session_id = Some(sid.clone());
                self.session.provider_session_id = Some(sid);
            }
            StreamEvent::UpstreamProvider { provider } => {
                // Log upstream provider for local trace output
                if trace {
                    eprintln!("[trace] upstream_provider={}", provider);
                }
                self.last_upstream_provider = Some(provider);
            }
            StreamEvent::OpenAIReasoning {
                id,
                summary,
                encrypted_content,
                status,
            } => {
                if round.store_reasoning_content {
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
                        trigger.clone(),
                    ));
                }
                if print_output {
                    let tokens_str = pre_tokens
                        .map(|t| format!(" ({} tokens)", t))
                        .unwrap_or_else(String::new);
                    crate::terminal_println!("📦 Context compacted ({}){}", trigger, tokens_str);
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
                // Execute native tool and send result back to SDK bridge
                if trace {
                    eprintln!(
                        "[trace] native_tool_call request_id={} tool={}",
                        request_id, tool_name
                    );
                }
                self.run_native_callback(receipts, request_id, tool_name, input)
                    .await?;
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

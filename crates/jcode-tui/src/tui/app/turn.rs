// Purpose: Prepare local provider requests and drive redraw, input, streaming, retry and follow-up work.
// Invariants: Finalize usage and pin bookkeeping on every exit and omit ephemeral memory from cache signatures.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/turn.rs
// ├── crates/jcode-app-core/src/network_retry.rs
// ├── crates/jcode-app-core/src/perf.rs
// ├── crates/jcode-app-core/src/tool/registry_handles.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/config/cache.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/accessors.rs
// ├── crates/jcode-logging/src/watchdog.rs
// ├── crates/jcode-message-types/src/conversation.rs
// ├── crates/jcode-message-types/src/tool_prompt_size.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-provider-core/src/simple_completion.rs
// ├── crates/jcode-telemetry-core/src/usage.rs
// ├── crates/jcode-tui-core/src/stream_buffer.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/cache_request.rs
// ├── crates/jcode-tui/src/tui/app/commands_review/controls.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/recovery.rs
// ├── crates/jcode-tui/src/tui/app/input/reasoning_region.rs
// ├── crates/jcode-tui/src/tui/app/input/redraw.rs
// ├── crates/jcode-tui/src/tui/app/input/session_save.rs
// ├── crates/jcode-tui/src/tui/app/keyed_tool_tests.rs
// ├── crates/jcode-tui/src/tui/app/local/events.rs
// ├── crates/jcode-tui/src/tui/app/local/usage.rs
// ├── crates/jcode-tui/src/tui/app/rewind/local.rs
// ├── crates/jcode-tui/src/tui/app/run_shell.rs
// ├── crates/jcode-tui/src/tui/app/run_shell/repaint.rs
// ├── crates/jcode-tui/src/tui/app/spinner_ticker.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/tasks_dialog.rs
// ├── crates/jcode-tui/src/tui/app/turn/events.rs
// ├── crates/jcode-tui/src/tui/app/turn/execute.rs
// ├── crates/jcode-tui/src/tui/app/turn/response.rs
// ├── crates/jcode-tui/src/tui/app/turn/tool_events.rs
// ├── crates/jcode-tui/src/tui/app/turn_memory.rs
// ├── crates/jcode-tui/src/tui/app/turn_prepared_turn.rs
// ├── crates/jcode-tui/src/tui/app/turn_receipts.rs
// ├── crates/jcode-tui/src/tui/app/turn_recovery.rs
// ├── crates/jcode-tui/src/tui/app/turn_recovery_tests.rs
// ├── crates/jcode-tui/src/tui/app/turn_streaming_tools.rs
// ├── crates/jcode-tui/src/tui/app/turn_system_reminder.rs
// ├── crates/jcode-tui/src/tui/app/turn_wait.rs
// ├── crates/jcode-tui/src/tui/app/window_account/local.rs
// ├── crates/jcode-tui/src/tui/redraw_schedule/cadence.rs
// ├── crates/jcode-tui/src/tui/terminal_events.rs
// ├── external: anyhow [runtime]
// ├── external: futures [runtime]
// ├── external: ratatui [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/turn.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/input_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/local.rs
// └── crates/jcode-tui/src/tui/app/model_context_compaction_retry.rs
#[path = "turn_system_reminder.rs"]
pub(super) mod system_reminder;
use super::*;
#[path = "turn_prepared_turn.rs"]
mod prepared_turn;

use crate::message::ToolDefinition;
use crate::network_retry::{INFERENCE_NO_REPLAY, NativeToolRequests, NetworkRecoveryTracker};
use futures::TryStreamExt;

#[path = "turn_receipts.rs"]
mod receipts;
#[path = "turn_recovery.rs"]
mod recovery;
#[path = "turn_wait.rs"]
mod wait;

#[path = "turn_streaming_tools.rs"]
mod streaming_tools;
use streaming_tools::PendingStreamingTools;

mod events;
mod execute;
mod response;
mod tool_events;
use events::StreamStep;
use response::TurnResponse;

impl App {
    /// Run turn with interactive input handling (redraws UI, accepts input during streaming)
    pub(super) async fn run_turn_interactive(
        &mut self,
        terminal: &mut DefaultTerminal,
        event_stream: &mut EventStream,
        bus_receiver: Option<&mut tokio::sync::broadcast::Receiver<crate::bus::BusEvent>>,
    ) -> Result<()> {
        self.ensure_local_rewind_provider_reset().await?;
        // Same account bookkeeping as the server agent's turn: return home at
        // turn start, save a failover move on every exit path.
        let observed = self.local_account_turn_start();
        let view = wait::InlineView {
            terminal: Some(terminal),
            ..Default::default()
        };
        let result = self.run_inline_turn(view, event_stream, bus_receiver).await;
        self.local_account_turn_end(observed);
        result
    }

    async fn run_inline_turn(
        &mut self,
        mut view: wait::InlineView<'_>,
        event_stream: &mut (impl futures::Stream<Item = std::io::Result<Event>> + Unpin),
        mut bus_receiver: Option<&mut tokio::sync::broadcast::Receiver<crate::bus::BusEvent>>,
    ) -> Result<()> {
        let eager_stream_redraw = !crate::perf::tui_policy().enable_decorative_animations;
        let mut redraw_period = crate::tui::redraw_interval(self);
        let mut redraw_interval = super::run_shell::redraw_timer(redraw_period);
        let mut status_spinner_interval = super::run_shell::status_spinner_interval();
        let mut network_recovery = NetworkRecoveryTracker::new();
        let mut native_requests = NativeToolRequests::default();
        let mut executed = HashSet::new();
        let mut serving_account = self.serving_account();
        self.serving_route = None;
        self.upstream_provider = None;

        'turn_loop: loop {
            if self.cancel_requested {
                self.cancel_inline_turn();
                return Ok(());
            }
            self.streaming.response_output.reset();
            // Mark the turn as in-flight work: from here until the turn ends,
            // missing progress beats mean a real hang, not an idle client.
            let _turn_work = crate::logging::watchdog::begin_work("turn.request");
            crate::logging::watchdog::set_detail("provider request");
            let desired_redraw = crate::tui::redraw_interval(self);
            if desired_redraw != redraw_period {
                redraw_period = desired_redraw;
                redraw_interval = super::run_shell::redraw_timer(redraw_period);
            }

            self.status = ProcessingStatus::Sending;
            view.draw(self)?;
            super::run_shell::reset_status_spinner_interval(&mut status_spinner_interval, self);
            self.flush_pending_session_save();

            let repaired = self.repair_missing_tool_outputs();
            if repaired > 0 {
                let message = format!(
                    "Recovered {} missing tool output(s) from an interrupted turn.",
                    repaired
                );
                self.push_display_message(DisplayMessage::system(message));
                self.set_status_notice("Recovered missing tool outputs");
            }
            if let Some(summary) = self.summarize_tool_results_missing() {
                let message = format!(
                    "Tool outputs are missing for this turn. {}\n\nRun /fix to recover into a new session with context copied.",
                    summary
                );
                self.push_display_message(DisplayMessage::error(message));
                self.set_status_notice("Recovery needed");
                return Ok(());
            }

            let (provider_messages, compaction_event) = self.messages_for_provider();
            if let Some(event) = compaction_event {
                self.handle_compaction_event(event);
            }

            let provider = self.provider.clone();
            let mut inference =
                recovery::Attempt::new(provider.as_ref(), self.display_messages.len());
            let (tools, memory_pending, split_prompt) = if inference.provider_owned {
                // The remote agent supplies its own instructions, tools and
                // continuations. Never resubmit earlier work as a new task.
                if !provider_messages.last().is_some_and(|m| {
                    m.role == Role::User
                        && !m
                            .content
                            .iter()
                            .any(|b| matches!(b, ContentBlock::ToolResult { .. }))
                }) {
                    break;
                }
                (
                    Vec::new(),
                    None,
                    crate::prompt::SplitSystemPrompt {
                        static_part: self
                            .session
                            .system_prompt
                            .as_deref()
                            .unwrap_or("")
                            .to_owned(),
                        dynamic_part: String::new(),
                    },
                )
            } else {
                // Memory rides as an ephemeral tail message, never in the system
                // prompt, so recalled memories cannot invalidate the cached history.
                (
                    self.registry.definitions(None).await,
                    self.build_memory_prompt_nonblocking(&provider_messages),
                    self.build_system_prompt_split(None),
                )
            };
            self.context_info.tool_defs_count = tools.len();
            self.context_info.tool_defs_chars = ToolDefinition::aggregate_prompt_chars(&tools);
            if let Some(pending) = &memory_pending {
                let age_ms = pending.computed_at.elapsed().as_millis() as u64;
                self.show_injected_memory_context(
                    &pending.prompt,
                    pending.display_prompt.as_deref(),
                    pending.count,
                    age_ms,
                    pending.memory_ids.clone(),
                );
            }

            crate::logging::info(&format!(
                "TUI: API call starting ({} messages)",
                provider_messages.len()
            ));

            // Clone data needed for the API call to avoid borrow issues
            // The future would hold references across the select! which conflicts with handle_key
            let mut provider_messages = provider_messages;
            let cache_signature_len = provider_messages.len();
            if let Some(pending) = &memory_pending {
                provider_messages.push(Message::user(&format!(
                    "<system-reminder>\n{}\n</system-reminder>",
                    pending.prompt
                )));
            }
            let request_messages = if crate::config::config().features.message_timestamps {
                Message::with_timestamps(&provider_messages)
            } else {
                provider_messages
            };
            let session_id_clone = self.provider_session_id.clone();
            let static_part = split_prompt.static_part.clone();
            let dynamic_part = split_prompt.dynamic_part.clone();
            let request = receipts::InlineRequest::capture(self);
            self.begin_kv_cache_request(
                &request_messages[..cache_signature_len],
                &tools,
                &static_part,
                &dynamic_part,
            );

            // Treat connection failures just like errors delivered by an open
            // stream. Retries reuse this exact prompt and session snapshot.
            let open_stream = || {
                Box::pin(
                    futures::stream::once(async {
                        let api_start = Instant::now();
                        let stream = provider
                            .complete_split(
                                &request_messages,
                                &tools,
                                &static_part,
                                &dynamic_part,
                                session_id_clone.as_deref(),
                            )
                            .await?;
                        crate::logging::info(&format!(
                            "TUI: API stream opened in {:.2}s",
                            api_start.elapsed().as_secs_f64()
                        ));
                        Ok::<_, anyhow::Error>(stream)
                    })
                    .try_flatten(),
                )
            };
            let mut request_start = Instant::now();
            let mut stream = open_stream();
            let mut response = TurnResponse {
                provider_name: request.provider.clone(),
                store_reasoning_content: crate::provider::stores_reasoning_content_for_context(
                    &request.provider,
                ),
                ..Default::default()
            };
            self.stream_message_ended = false;
            let mut call_usage = request.new_usage();

            // wait_inline handles the interrupt and clears cancel_requested.
            // Keep its outcome until this attempt's measurements are settled.
            let mut wait_cancelled = false;
            let stream_result: Result<()> = loop {
                if self.cancel_requested || self.interleave_message.is_some() {
                    break Ok(());
                }
                let desired_redraw = crate::tui::redraw_interval(self);
                if desired_redraw != redraw_period {
                    redraw_period = desired_redraw;
                    redraw_interval = super::run_shell::redraw_timer(redraw_period);
                }
                // A terminal can disappear mid-stream. Leave through settlement,
                // not through `?` on run_inline_turn, even for redraw errors.
                macro_rules! attempt_try {
                    ($result:expr) => {
                        match $result {
                            Ok(value) => value,
                            Err(error) => break Err(error),
                        }
                    };
                }
                tokio::select! {
                    // Cheap single-cell spinner refresh between full redraws. This
                    // keeps the thinking/connecting spinner feeling responsive
                    // (especially in low-resource tiers where full redraws run at
                    // the ~1 Hz passive-liveness rate) by patching just the status
                    // cell. Only active while there is no streaming text to reveal.
                    _ = status_spinner_interval.tick(), if view.spinner.spinner_only_available(self) => {
                        if !attempt_try!(view.spin(self)) {
                            attempt_try!(view.draw(self));
                            super::run_shell::reset_status_spinner_interval(&mut status_spinner_interval, self);
                        }
                    }
                    // Redraw periodically
                    _ = redraw_interval.tick() => {
                        let _ = self.flush_pending_resize_redraw();
                        let ops = self.stream_buffer.flush_smooth_frame();
                        self.apply_stream_ops(ops);
                        // Poll for background compaction completion during streaming
                        self.poll_compaction_completion();
                        self.refresh_tasks_dialog();
                        attempt_try!(view.draw(self));
                        super::run_shell::reset_status_spinner_interval(&mut status_spinner_interval, self);
                    }
                    Some(bus_event) = async { Some(bus_receiver.as_mut()?.recv().await) } => {
                        if matches!(bus_event, Err(tokio::sync::broadcast::error::RecvError::Closed)) {
                            bus_receiver = None;
                        } else if super::local::handle_bus_event(self, bus_event) {
                            attempt_try!(view.draw(self));
                        }
                    }
                    Some(event) = event_stream.next() => {
                        if self.handle_inline_event(event) && !self.cancel_requested {
                            attempt_try!(view.draw(self));
                        }
                    }
                    stream_event = stream.next() => {
                        let event = match inference.accept(stream_event, &mut executed) {
                            Ok(Some(event)) => event,
                            Ok(None) => break Ok(()),
                            Err(error) => {
                                let recovery = attempt_try!(inference.recovery(error));
                                // Drop the failed transport before probing or waiting.
                                drop(stream);
                                let (tx, notices) = tokio::sync::mpsc::unbounded_channel();
                                let wait = network_recovery.wait_for_recovery(
                                    recovery.offline_only,
                                    futures::future::pending(),
                                    move |notice| { let _ = tx.send(notice); },
                                    Duration::from_secs(20),
                                    || crate::logging::watchdog::beat("turn.network_recovery"),
                                );
                                let outcome = attempt_try!(self.wait_inline(
                                    event_stream,
                                    bus_receiver.as_deref_mut(),
                                    |app| view.draw(app),
                                    Some(notices),
                                    wait,
                                ).await).unwrap_or(crate::network_retry::NetworkRecoveryOutcome::Cancelled);
                                let Some((attempt, max)) = attempt_try!(recovery.retry(outcome)) else {
                                    wait_cancelled = true;
                                    break Ok(());
                                };
                                stream = open_stream();
                                StreamEvent::RetryRollback { attempt, max }
                            }
                        };
                        crate::logging::watchdog::beat("turn.stream");
                        self.last_stream_activity = Some(Instant::now());
                        let step = match event {
                            StreamEvent::RetryRollback { attempt, max } => {
                                let usage = std::mem::replace(&mut call_usage, request.new_usage());
                                self.finish_inline_attempt(usage, false, &request, request_start.elapsed())
                                    .await;
                                request_start = Instant::now();
                                self.rollback_turn_attempt(attempt, max, &mut response, &mut inference);
                                StreamStep::redraw_if(eager_stream_redraw)
                            }
                            StreamEvent::NativeToolCall {
                                request_id,
                                tool_name,
                                input,
                            } => {
                                let sender = attempt_try!(native_requests.claim(&request_id, provider.native_result_sender()));
                                let ctx = crate::tool::ToolContext {
                                    session_id: self.session_id().to_string(),
                                    message_id: self.session_id().to_string(),
                                    tool_call_id: request_id.clone(),
                                    working_dir: self.session.working_dir.as_deref().map(PathBuf::from),
                                    stdin_request_tx: None,
                                    graceful_shutdown_signal: None,
                                    execution_mode: crate::tool::ToolExecutionMode::AgentTurn,
                                };
                                // Native callbacks can complete without a transcript tool block.
                                self.poke_timing.guard = Default::default();
                                self.status = ProcessingStatus::RunningTool(tool_name.clone());
                                let execute = receipts::execute_native(self.registry.clone(), sender, ctx, tool_name.clone(), input.clone());
                                let Some(result) = attempt_try!(self.wait_inline(
                                    event_stream,
                                    bus_receiver.as_deref_mut(),
                                    |app| view.draw(app),
                                    None,
                                    execute,
                                ).await) else {
                                    wait_cancelled = true;
                                    break Ok(());
                                };
                                if let Err(mut error) = result {
                                    if error.is::<crate::tool::remote_exec::UnknownToolOutcome>() {
                                        attempt_try!(self.checkpoint_uncertain_callback(request_id, tool_name, input, &mut error));
                                    }
                                    break Err(error);
                                }
                                self.status = ProcessingStatus::Streaming;
                                StreamStep::Continue
                            }
                            event => self.apply_turn_stream_event(
                                event,
                                &mut response,
                                &mut call_usage,
                                &request,
                                provider.as_ref(),
                                &mut serving_account,
                                eager_stream_redraw,
                            ),
                        };
                        match step {
                            StreamStep::Continue => {}
                            StreamStep::Redraw => attempt_try!(view.draw(self)),
                            StreamStep::Skip => continue,
                        }
                        if attempt_try!(self.checkpoint_inline_receipts(
                            &mut response.text_content,
                            &mut response.tool_calls,
                            &mut response.sdk_tool_results,
                        )) {
                            inference.checkpoint(self);
                        }
                    }
                }
            };

            let interrupted =
                wait_cancelled || self.cancel_requested || self.interleave_message.is_some();
            let result = stream_result.and_then(|()| {
                if interrupted {
                    return Ok(());
                }
                // A remote agent may relay unmatched display-only results.
                if !response.sdk_tool_results.is_empty() && !inference.provider_owned {
                    anyhow::bail!(
                        "{INFERENCE_NO_REPLAY}: unmatched tool receipt, skipping local execution"
                    );
                }
                inference.prepare_calls(
                    &mut response.tool_calls,
                    &response.pending_tools,
                    &mut executed,
                )
            });
            // Rejected attempts may incur usage, but cannot replace context.
            let stored_usage = self
                .finish_inline_attempt(
                    call_usage,
                    result.is_ok() && !interrupted,
                    &request,
                    request_start.elapsed(),
                )
                .await;
            if wait_cancelled {
                inference.rollback(self);
                return Ok(());
            }
            if let Err(error) = result {
                inference.discard_drafts(self, false);
                self.clear_streaming_render_state();
                self.streaming.response_output.reset();
                self.stream_buffer.clear();
                self.streaming_tool_calls.clear();
                return Err(error);
            }
            if interrupted {
                // A streamed request without its final boundary is only a draft,
                // not evidence that a tool ran or should be repaired later.
                inference.discard_drafts(self, false);
                response.tool_calls.clear();
                if self.cancel_requested && !response.text_content.is_empty() {
                    response
                        .text_content
                        .push_str("\n\n[generation interrupted by user]");
                }
            } else {
                if let Some(sid) = response.response_session_id.take() {
                    self.provider_session_id = Some(sid);
                }
                network_recovery.record_success();
            }

            let assistant_message_id =
                self.commit_turn_history(&response, stored_usage, interrupted)?;
            if interrupted {
                if self.finish_interrupted_turn() {
                    return Ok(());
                }
                continue 'turn_loop;
            }
            self.commit_turn_display(&mut response)?;

            // A remote agent owns the continuation, including any generated images.
            if inference.provider_owned {
                break;
            }
            // If no tool calls, we're done
            if response.tool_calls.is_empty() {
                if !response.generated_image_contexts.is_empty() {
                    self.append_generated_contexts(response.generated_image_contexts);
                    crate::logging::info(
                        "Continuing turn so model can inspect generated image visual context",
                    );
                    continue;
                }
                break;
            }

            if self
                .execute_turn_tools(
                    std::mem::take(&mut response.tool_calls),
                    assistant_message_id,
                    &mut view,
                    event_stream,
                )
                .await?
                .is_break()
            {
                return Ok(());
            }
            self.append_generated_contexts(response.generated_image_contexts);
        }

        super::commands::maybe_trigger_autoreview_local(self);
        super::commands::maybe_trigger_autojudge_local(self);
        Ok(())
    }
}

#[cfg(test)]
#[path = "keyed_tool_tests.rs"]
mod keyed_tool_tests;

#[cfg(test)]
#[path = "turn_recovery_tests.rs"]
mod recovery_tests;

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
// ├── crates/jcode-tui/src/tui/app/turn/api_wait_input.rs
// ├── crates/jcode-tui/src/tui/app/turn/events.rs
// ├── crates/jcode-tui/src/tui/app/turn/execute.rs
// ├── crates/jcode-tui/src/tui/app/turn/network.rs
// ├── crates/jcode-tui/src/tui/app/turn/response.rs
// ├── crates/jcode-tui/src/tui/app/turn/stream_input.rs
// ├── crates/jcode-tui/src/tui/app/turn/tool_events.rs
// ├── crates/jcode-tui/src/tui/app/turn_memory.rs
// ├── crates/jcode-tui/src/tui/app/turn_prepared_turn.rs
// ├── crates/jcode-tui/src/tui/app/turn_streaming_tools.rs
// ├── crates/jcode-tui/src/tui/app/turn_system_reminder.rs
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

#[path = "turn_streaming_tools.rs"]
mod streaming_tools;
use streaming_tools::PendingStreamingTools;

mod api_wait_input;
mod events;
mod execute;
mod network;
mod response;
mod stream_input;
mod tool_events;
use events::StreamStep;
use response::TurnResponse;
use stream_input::StreamInput;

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
        let mut call_usage = jcode_provider_core::SimpleCompletionUsage::default();
        let result = self
            .run_turn_interactive_inner(terminal, event_stream, bus_receiver, &mut call_usage)
            .await;
        // Cancellation and errors can exit before the normal stream drain.
        super::local::finish_call_usage(self, &mut call_usage);
        self.local_account_turn_end(observed);
        result
    }

    async fn run_turn_interactive_inner(
        &mut self,
        terminal: &mut DefaultTerminal,
        event_stream: &mut EventStream,
        mut bus_receiver: Option<&mut tokio::sync::broadcast::Receiver<crate::bus::BusEvent>>,
        call_usage: &mut jcode_provider_core::SimpleCompletionUsage,
    ) -> Result<()> {
        let eager_stream_redraw = !crate::perf::tui_policy().enable_decorative_animations;
        let mut redraw_period = crate::tui::redraw_interval(self);
        let mut redraw_interval = super::run_shell::redraw_timer(redraw_period);
        let mut status_spinner_interval = super::run_shell::status_spinner_interval();
        let mut status_spinner_renderer = super::run_shell::StatusSpinnerRenderer::default();

        'turn_loop: loop {
            // Network retries can jump directly here from an open stream.
            super::local::finish_call_usage(self, call_usage);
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
            status_spinner_renderer.draw_full(self, terminal)?;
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

            let tools = self.registry.definitions(None).await;
            // Non-blocking memory: uses pending result from last turn, spawns check for next turn
            let memory_pending = self.build_memory_prompt_nonblocking(&provider_messages);
            // Use split prompt for better caching - static content cached, dynamic not.
            // Memory rides as an ephemeral tail message, never in the system
            // prompt, so recalled memories cannot invalidate the cached history.
            let split_prompt = self.build_system_prompt_split(None);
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
            let api_start = std::time::Instant::now();

            // Clone data needed for the API call to avoid borrow issues
            // The future would hold references across the select! which conflicts with handle_key
            let provider = self.provider.clone();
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
            self.begin_kv_cache_request(
                &request_messages[..cache_signature_len],
                &tools,
                &static_part,
                &dynamic_part,
            );

            // Make API call non-blocking - poll it in select! so we can handle input while waiting
            let mut api_future = std::pin::pin!(provider.complete_split(
                &request_messages,
                &tools,
                &static_part,
                &dynamic_part,
                session_id_clone.as_deref()
            ));

            let mut stream = loop {
                tokio::select! {
                    biased;
                    // Handle keyboard input while waiting for API
                    event = event_stream.next() => {
                        if self.handle_api_wait_input(event, terminal, &mut status_spinner_renderer, &mut status_spinner_interval)?.is_break() {
                            return Ok(());
                        }
                    }
                    // Redraw periodically
                    _ = status_spinner_interval.tick(), if status_spinner_renderer.spinner_only_available(self) => {
                        if !status_spinner_renderer.draw_status_spinner_only(self, terminal)? {
                            status_spinner_renderer.draw_full(self, terminal)?;
                            super::run_shell::reset_status_spinner_interval(&mut status_spinner_interval, self);
                        }
                    }
                    _ = redraw_interval.tick() => {
                        let _ = self.flush_pending_resize_redraw();
                        self.refresh_tasks_dialog();
                        status_spinner_renderer.draw_full(self, terminal)?;
                        super::run_shell::reset_status_spinner_interval(&mut status_spinner_interval, self);
                    }
                    bus_event = async {
                        match bus_receiver.as_mut() {
                            Some(rx) => rx.recv().await,
                            None => futures::future::pending::<std::result::Result<crate::bus::BusEvent, tokio::sync::broadcast::error::RecvError>>().await,
                        }
                    } => {
                        if super::local::handle_bus_event(self, bus_event) {
                            status_spinner_renderer.draw_full(self, terminal)?;
                            super::run_shell::reset_status_spinner_interval(&mut status_spinner_interval, self);
                        }
                    }
                    // Poll API call
                    result = &mut api_future => {
                        match result {
                            Ok(stream) => break stream,
                            Err(err) => {
                                if let Some(reason) = crate::network_retry::classify_network_interruption(err.as_ref()) {
                                    self.wait_for_turn_network(Some(reason), terminal, &mut status_spinner_renderer, Some(&mut status_spinner_interval)).await?;
                                    continue 'turn_loop;
                                }
                                return Err(err);
                            }
                        }
                    }
                }
            };

            crate::logging::info(&format!(
                "TUI: API stream opened in {:.2}s",
                api_start.elapsed().as_secs_f64()
            ));

            let model_at_request_start = self.provider.model();
            let mut interleaved = false; // Track if we interleaved a message mid-stream
            let provider_name = self.provider.name().to_string();
            let store_reasoning_content =
                crate::provider::stores_reasoning_content_for_context(&provider_name);
            let mut response = TurnResponse {
                model_at_request_start,
                provider_name,
                store_reasoning_content,
                ..Default::default()
            };

            // Stream with input handling
            loop {
                let desired_redraw = crate::tui::redraw_interval(self);
                if desired_redraw != redraw_period {
                    redraw_period = desired_redraw;
                    redraw_interval = super::run_shell::redraw_timer(redraw_period);
                }
                tokio::select! {
                    // Cheap single-cell spinner refresh between full redraws. This
                    // keeps the thinking/connecting spinner feeling responsive
                    // (especially in low-resource tiers where full redraws run at
                    // the ~1 Hz passive-liveness rate) by patching just the status
                    // cell. Only active while there is no streaming text to reveal.
                    _ = status_spinner_interval.tick(), if status_spinner_renderer.spinner_only_available(self) => {
                        if !status_spinner_renderer.draw_status_spinner_only(self, terminal)? {
                            status_spinner_renderer.draw_full(self, terminal)?;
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
                        status_spinner_renderer.draw_full(self, terminal)?;
                        super::run_shell::reset_status_spinner_interval(&mut status_spinner_interval, self);
                    }
                    bus_event = async {
                        match bus_receiver.as_mut() {
                            Some(rx) => rx.recv().await,
                            None => futures::future::pending::<std::result::Result<crate::bus::BusEvent, tokio::sync::broadcast::error::RecvError>>().await,
                        }
                    } => {
                        if super::local::handle_bus_event(self, bus_event) {
                            status_spinner_renderer.draw_full(self, terminal)?;
                        }
                    }
                    // Handle keyboard input
                    event = event_stream.next() => {
                        match self.handle_turn_input(event, &mut response, &mut status_spinner_renderer, terminal)? {
                            StreamInput::Continue => {}
                            StreamInput::Cancel => return Ok(()),
                            StreamInput::Interleave => {
                                interleaved = true;
                                break;
                            }
                        }
                    }
                    // Handle stream events
                    stream_event = stream.next() => {
                        match stream_event {
                            Some(Ok(event)) => {
                                match self.apply_turn_stream_event(
                                    event, &mut response, provider.as_ref(), call_usage, terminal,
                                    &mut status_spinner_renderer, eager_stream_redraw,
                                ).await? {
                                    StreamStep::Continue => {}
                                    StreamStep::Finish => break,
                                    StreamStep::Retry => continue 'turn_loop,
                                }
                            }
                            Some(Err(e)) => {
                                if response.can_retry(self)
                                    && let Some(reason) = crate::network_retry::classify_network_interruption(e.as_ref())
                                {
                                    self.wait_for_turn_network(Some(reason), terminal, &mut status_spinner_renderer, None).await?;
                                    continue 'turn_loop;
                                }
                                return Err(e);
                            }
                            None => {
                                if response.can_retry(self) {
                                    self.wait_for_turn_network(None, terminal, &mut status_spinner_renderer, None).await?;
                                    continue 'turn_loop;
                                }
                                break;
                            }
                        }
                    }
                }
            }

            // Record before the interleave early-continue: an interrupted call
            // still consumed whatever the provider reported.
            let usage = super::local::finish_call_usage(self, call_usage);
            crate::telemetry::record_simple_completion_usage(
                Some(&self.session.id),
                &response.provider_name,
                &response.model_at_request_start,
                crate::telemetry::UsageSource::Agent,
                usage,
            );

            // If we interleaved a message, skip post-processing and go straight to new API call
            if interleaved {
                continue;
            }

            let assistant_message_id = self.commit_turn_response(&mut response)?;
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
                    &mut response,
                    assistant_message_id,
                    terminal,
                    event_stream,
                    &mut status_spinner_renderer,
                    &mut redraw_interval,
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

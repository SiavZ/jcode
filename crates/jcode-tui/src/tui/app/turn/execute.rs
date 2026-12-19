// Purpose: Commit provider-executed results or run local tools while servicing input and bus events.
// Invariants: Reuse SDK results exactly once and preserve partial display state on cancellation.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/turn/execute.rs
// ├── crates/jcode-app-core/src/tool/registry_handles.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/bus/payloads.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/memory/activity.rs
// ├── crates/jcode-base/src/session/messages.rs
// ├── crates/jcode-logging/src/watchdog.rs
// ├── crates/jcode-memory-types/src/lib.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-message-types/src/conversation.rs
// ├── crates/jcode-tool-core/src/lib.rs
// ├── crates/jcode-tui-core/src/korean_input.rs
// ├── crates/jcode-tui-core/src/stream_buffer.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state.rs
// ├── crates/jcode-tui/src/tui/app/input/events.rs
// ├── crates/jcode-tui/src/tui/app/input/followups.rs
// ├── crates/jcode-tui/src/tui/app/input/paste_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/input/reasoning_region.rs
// ├── crates/jcode-tui/src/tui/app/input/redraw.rs
// ├── crates/jcode-tui/src/tui/app/input/shortcuts.rs
// ├── crates/jcode-tui/src/tui/app/input/streaming.rs
// ├── crates/jcode-tui/src/tui/app/local/events.rs
// ├── crates/jcode-tui/src/tui/app/navigation/mouse.rs
// ├── crates/jcode-tui/src/tui/app/observe.rs
// ├── crates/jcode-tui/src/tui/app/run_shell/repaint.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_panels.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/tasks_dialog.rs
// ├── crates/jcode-tui/src/tui/app/turn/response.rs
// ├── crates/jcode-tui/src/tui/app/voice_input.rs
// ├── crates/jcode-tui/src/tui/terminal_events.rs
// ├── crates/jcode-tui/src/tui/terminal_modes.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: crossterm [runtime]
// ├── external: futures [runtime]
// ├── external: ratatui [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/turn/execute.rs
// └── crates/jcode-tui/src/tui/app/turn.rs
use super::*;

impl App {
    pub(super) async fn execute_turn_tools(
        &mut self,
        response: &mut TurnResponse,
        assistant_message_id: Option<String>,
        terminal: &mut DefaultTerminal,
        event_stream: &mut EventStream,
        status_spinner_renderer: &mut run_shell::StatusSpinnerRenderer,
        redraw_interval: &mut tokio::time::Interval,
    ) -> Result<std::ops::ControlFlow<()>> {
        // Execute tools with input handling (non-blocking)
        // SDK may have executed some tools, but custom tools need local execution
        for tc in response.tool_calls.drain(..) {
            self.status = ProcessingStatus::RunningTool(tc.name.clone());
            self.observe_tool_call(&tc);
            if matches!(tc.name.as_str(), "memory") {
                crate::memory::set_state(crate::tui::info_widget::MemoryState::Embedding);
            }
            status_spinner_renderer.draw_full(self, terminal)?;

            let message_id = assistant_message_id
                .clone()
                .unwrap_or_else(|| self.session.id.clone());

            // Check if SDK already executed this tool
            if let Some((sdk_content, sdk_is_error)) = response.sdk_tool_results.remove(&tc.id) {
                // Use SDK result
                Bus::global().publish(BusEvent::ToolUpdated(ToolEvent {
                    session_id: self.session.id.clone(),
                    message_id: message_id.clone(),
                    tool_call_id: tc.id.clone(),
                    tool_name: tc.name.clone(),
                    status: if sdk_is_error {
                        ToolStatus::Error
                    } else {
                        ToolStatus::Completed
                    },
                    intent: tc.intent.clone(),
                    title: None,
                }));

                // Update the tool's DisplayMessage with the output
                let display_output = if sdk_is_error
                    && !sdk_content.starts_with("Error:")
                    && !sdk_content.starts_with("error:")
                    && !sdk_content.starts_with("Failed:")
                {
                    format!("Error: {}", sdk_content)
                } else {
                    sdk_content.clone()
                };
                let _ = self.replace_latest_tool_display_message(&tc.id, None, display_output);
                if let Some(seconds) = DisplayMessage::tool_duration_from_output(&sdk_content) {
                    self.set_latest_tool_duration(&tc.id, seconds);
                }

                self.observe_tool_result(&tc, &sdk_content, sdk_is_error, None);
                self.note_tool_completed(&tc, sdk_is_error);
                self.note_todo_gate_result(&tc, &sdk_content, sdk_is_error);

                self.add_provider_message(Message {
                    role: Role::User,
                    content: vec![ContentBlock::ToolResult {
                        tool_use_id: tc.id.clone(),
                        content: sdk_content,
                        is_error: if sdk_is_error { Some(true) } else { None },
                    }]
                    .into(),
                    timestamp: Some(chrono::Utc::now()),
                    tool_duration_ms: None,
                });
                self.session.add_message(
                    Role::User,
                    vec![ContentBlock::ToolResult {
                        tool_use_id: tc.id.clone(),
                        content: String::new(), // Already added to messages above
                        is_error: if sdk_is_error { Some(true) } else { None },
                    }],
                );
                self.session.save()?;
                continue;
            }

            // Execute locally
            let ctx = ToolContext {
                session_id: self.session.id.clone(),
                message_id: message_id.clone(),
                tool_call_id: tc.id.clone(),
                working_dir: self.session.working_dir.as_deref().map(PathBuf::from),
                stdin_request_tx: None,
                graceful_shutdown_signal: None,
                execution_mode: crate::tool::ToolExecutionMode::AgentTurn,
            };

            Bus::global().publish(BusEvent::ToolUpdated(ToolEvent {
                session_id: self.session.id.clone(),
                message_id: message_id.clone(),
                tool_call_id: tc.id.clone(),
                tool_name: tc.name.clone(),
                status: ToolStatus::Running,
                intent: tc.intent.clone(),
                title: None,
            }));

            // Make tool execution non-blocking - poll in select! so we can handle input
            // Clone registry to avoid borrow issues
            let registry = self.registry.clone();
            let tool_name = tc.name.clone();
            let tool_input = tc.input.clone();
            let tool_start = Instant::now();
            let _tool_work = crate::logging::watchdog::begin_work("turn.tool");
            crate::logging::watchdog::set_detail(format!("tool={tool_name}"));
            let mut tool_future = std::pin::pin!(registry.execute(&tool_name, tool_input, ctx));

            // Subscribe to bus for subagent status updates
            let mut bus_receiver = Bus::global().subscribe();
            self.subagent_status = None; // Clear previous status
            self.batch_progress = None; // Clear previous batch progress

            let result = loop {
                tokio::select! {
                    biased;
                    // Handle keyboard input while tool executes
                    event = event_stream.next() => {
                        match event {
                            Some(Ok(Event::Key(key))) => {
                                let key = jcode_tui_core::korean_input::normalize_key_event(key);
                                self.update_copy_badge_key_event(key);
                                self.observe_voice_key_release(&key);
                                if !self.handle_voice_key_event(&key) && matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat) {
                                    let scroll_only = super::super::input::is_scroll_only_key(self, key.code, key.modifiers);
                                    let _ = self.handle_key_press_event(key);
                                    if self.cancel_requested {
                                        self.cancel_requested = false;
                                        self.interleave_message = None;
                                        self.pending_soft_interrupts.clear();
                                        self.pending_soft_interrupt_requests.clear();
                                        // Partial text+tool_calls were already saved
                                        // to the session before tool execution started.
                                        // Just preserve the visual streaming content.
                                        let ops = self.stream_buffer.flush();
                                        self.apply_stream_ops(ops);
                                        if !self.streaming.streaming_text.is_empty() {
                                            let content = self.take_streaming_text();
                                            let content = self.collapse_reasoning_for_commit(content);
                                            if !content.trim().is_empty() {
                                            self.push_display_message(DisplayMessage {
                                                role: "assistant".to_string(),
                                                content,
                                                tool_calls: Vec::new(),
                                                duration_secs: self.display_turn_duration_secs(),
                                                title: None,
                                                tool_data: None,
                                            });
                                            }
                                        }
                                        self.clear_streaming_render_state();
                                        self.stream_buffer.clear();
                                        self.streaming_tool_calls.clear();
                                        self.batch_progress = None;
                                        self.schedule_queued_dispatch_after_interrupt();
                                        self.push_display_message(DisplayMessage::system("Interrupted"));
                                        return Ok(std::ops::ControlFlow::Break(()));
                                    }

                                    if !scroll_only {
                                        status_spinner_renderer.draw_full(self, terminal)?;
                                    }
                                }
                            }
                            Some(Ok(Event::Paste(text))) => {
                                self.handle_paste(text);
                                status_spinner_renderer.draw_full(self, terminal)?;
                            }
                            Some(Ok(Event::FocusGained)) => {
                                // Track focus state during tool execution so
                                // unfocused animations and feature unlocks
                                // react to the user clicking back into the
                                // terminal. Without this arm the focus-in
                                // byte leaks into the catch-all and the app
                                // stays stuck in "unfocused" mode.
                                crate::tui::reapply_configured_terminal_modes_after_focus();
                                self.note_client_focus(true);
                                let _ = self.set_client_focused(true);
                            }
                            Some(Ok(Event::FocusLost)) => {
                                self.set_client_focused(false);
                            }
                            Some(Ok(Event::Mouse(mouse))) => {
                                if !matches!(mouse.kind, MouseEventKind::Moved) {
                                    let scroll_only = self.handle_mouse_event(mouse);
                                    if !scroll_only {
                                        status_spinner_renderer.draw_full(self, terminal)?;
                                    }
                                }
                            }
                            Some(Ok(Event::Resize(_, _))) => {
                                if self.should_redraw_after_resize() {
                                    status_spinner_renderer.draw_full(self, terminal)?;
                                }
                            }
                            Some(Err(error)) => {
                                // Never propagate Err out of the tool-execution
                                // event loop; a transient ConPTY sync error
                                // during a focus event used to crash the tokio
                                // task and shut the runtime down. Log and keep
                                // going.
                                crate::logging::warn(&format!(
                                    "tui: transient event-stream error during tool exec: {error}"
                                ));
                            }
                            _ => {}
                        }
                    }
                    // Listen for subagent/batch status updates
                    bus_event = bus_receiver.recv() => {
                        let mut needs_redraw = false;
                        match bus_event {
                            Ok(BusEvent::SubagentStatus(status)) => {
                                if status.session_id == self.session.id {
                                    let display = if let Some(model) = &status.model {
                                        format!("{} · {}", status.status, model)
                                    } else {
                                        status.status
                                    };
                                    self.subagent_status = Some(display);
                                    needs_redraw = true;
                                }
                            }
                            Ok(BusEvent::BatchProgress(progress)) => {
                                if progress.session_id == self.session.id {
                                    self.batch_progress = Some(progress);
                                    needs_redraw = true;
                                }
                            }
                            Ok(BusEvent::SidePanelUpdated(update)) => {
                                if update.session_id == self.session.id {
                                    self.set_side_panel_snapshot(update.snapshot);
                                    needs_redraw = true;
                                }
                            }
                            other => {
                                needs_redraw |= super::super::local::handle_bus_event(self, other);
                            }
                        }
                        if needs_redraw {
                            status_spinner_renderer.draw_full(self, terminal)?;
                        }
                    }
                    // Redraw periodically
                    _ = redraw_interval.tick() => {
                        let _ = self.flush_pending_resize_redraw();
                        self.refresh_tasks_dialog();
                        status_spinner_renderer.draw_full(self, terminal)?;
                    }
                    // Poll tool execution
                    result = &mut tool_future => {
                        break result;
                    }
                }
            };

            self.subagent_status = None; // Clear status after tool completes
            self.batch_progress = None; // Clear batch progress after tool completes
            let tool_duration_ms = tool_start.elapsed().as_millis() as u64;
            let (output, is_error, tool_title) = match result {
                Ok(o) => {
                    Bus::global().publish(BusEvent::ToolUpdated(ToolEvent {
                        session_id: self.session.id.clone(),
                        message_id: message_id.clone(),
                        tool_call_id: tc.id.clone(),
                        tool_name: tc.name.clone(),
                        status: ToolStatus::Completed,
                        intent: tc.intent.clone(),
                        title: o.title.clone(),
                    }));
                    (o.output, false, o.title)
                }
                Err(e) => {
                    Bus::global().publish(BusEvent::ToolUpdated(ToolEvent {
                        session_id: self.session.id.clone(),
                        message_id: message_id.clone(),
                        tool_call_id: tc.id.clone(),
                        tool_name: tc.name.clone(),
                        status: ToolStatus::Error,
                        intent: tc.intent.clone(),
                        title: None,
                    }));
                    (format!("Error: {}", e), true, None)
                }
            };

            // Update the tool's DisplayMessage with the output
            let _ = self.replace_latest_tool_display_message(
                &tc.id,
                tool_title.clone(),
                output.clone(),
            );

            self.set_latest_tool_duration(&tc.id, tool_duration_ms as f32 / 1000.0);
            self.add_provider_message(Message::tool_result_with_duration(
                &tc.id,
                &output,
                is_error,
                Some(tool_duration_ms),
            ));
            self.session.add_message_with_duration(
                Role::User,
                vec![ContentBlock::ToolResult {
                    tool_use_id: tc.id.clone(),
                    content: output.clone(),
                    is_error: if is_error { Some(true) } else { None },
                }],
                Some(tool_duration_ms),
            );
            self.observe_tool_result(&tc, &output, is_error, tool_title.as_deref());
            self.note_tool_completed(&tc, is_error);
            self.note_todo_gate_result(&tc, &output, is_error);
            let _ = self.session.save();
        }
        Ok(std::ops::ControlFlow::Continue(()))
    }
}

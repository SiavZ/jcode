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
use anyhow::Context;

impl App {
    pub(super) async fn execute_turn_tools(
        &mut self,
        tool_calls: Vec<ToolCall>,
        assistant_message_id: Option<String>,
        view: &mut super::wait::InlineView<'_>,
        event_stream: &mut (impl futures::Stream<Item = std::io::Result<Event>> + Unpin),
    ) -> Result<std::ops::ControlFlow<()>> {
        // Execute tools with input handling (non-blocking)
        for tc in tool_calls {
            self.status = ProcessingStatus::RunningTool(tc.name.clone());
            self.observe_tool_call(&tc);
            if matches!(tc.name.as_str(), "memory") {
                crate::memory::set_state(crate::tui::info_widget::MemoryState::Embedding);
            }
            view.draw(self)?;

            let message_id = assistant_message_id
                .clone()
                .unwrap_or_else(|| self.session.id.clone());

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

            // Subscribe to bus for subagent status updates
            let mut bus_receiver = Bus::global().subscribe();
            self.subagent_status = None; // Clear previous status
            self.batch_progress = None; // Clear previous batch progress

            // Input, bus events and the fork's tasks-dialog refresh are
            // serviced by wait_inline while the tool runs.
            let Some(result) = self
                .wait_inline(
                    event_stream,
                    Some(&mut bus_receiver),
                    |app| view.draw(app),
                    None,
                    registry.execute(&tool_name, tool_input, ctx),
                )
                .await?
            else {
                return Ok(std::ops::ControlFlow::Break(()));
            };

            self.subagent_status = None; // Clear status after tool completes
            self.batch_progress = None; // Clear batch progress after tool completes
            let tool_duration_ms = tool_start.elapsed().as_millis() as u64;
            let mut stop = None;
            let (output, is_error, tool_title, blocks) = match result {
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
                    let blocks = Message::tool_result(&tc.id, &o.output, false).content;
                    (o.output, false, o.title, blocks)
                }
                Err(mut e) => {
                    Bus::global().publish(BusEvent::ToolUpdated(ToolEvent {
                        session_id: self.session.id.clone(),
                        message_id: message_id.clone(),
                        tool_call_id: tc.id.clone(),
                        tool_name: tc.name.clone(),
                        status: ToolStatus::Error,
                        intent: tc.intent.clone(),
                        title: None,
                    }));
                    let (output, blocks) = crate::agent::tool_error_result(&tc.id, &mut e);
                    if e.is::<crate::tool::remote_exec::UnknownToolOutcome>() {
                        stop = Some(e);
                    }
                    (output, true, None, blocks.into())
                }
            };

            // Update the tool's DisplayMessage with the output
            let _ = self.replace_latest_tool_display_message(
                &tc.id,
                tool_title.clone(),
                output.clone(),
            );

            self.set_latest_tool_duration(&tc.id, tool_duration_ms as f32 / 1000.0);
            self.add_provider_message(Message {
                role: Role::User,
                content: blocks.clone(),
                timestamp: Some(chrono::Utc::now()),
                tool_duration_ms: Some(tool_duration_ms),
            });
            self.session
                .add_message_with_duration(Role::User, blocks, Some(tool_duration_ms));
            self.observe_tool_result(&tc, &output, is_error, tool_title.as_deref());
            self.note_tool_completed(&tc, is_error);
            self.note_todo_gate_result(&tc, &output, is_error);
            if let Some(error) = stop {
                self.repair_missing_tool_outputs();
                self.session.save().context(INFERENCE_NO_REPLAY)?;
                return Err(error);
            }
            self.session.save().context(INFERENCE_NO_REPLAY)?;
        }
        Ok(std::ops::ControlFlow::Continue(()))
    }
}

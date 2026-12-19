// Purpose: Handle terminal input during generation and distinguish cancellation from interleaved user text.
// Invariants: Drain pending calls before preserving partial output and keep transient terminal errors nonfatal.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/turn/stream_input.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/session/messages.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-message-types/src/conversation.rs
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
// ├── crates/jcode-tui/src/tui/app/navigation/mouse.rs
// ├── crates/jcode-tui/src/tui/app/run_shell/repaint.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/turn/response.rs
// ├── crates/jcode-tui/src/tui/app/turn_streaming_tools.rs
// ├── crates/jcode-tui/src/tui/app/voice_input.rs
// ├── crates/jcode-tui/src/tui/terminal_modes.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: crossterm [runtime]
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/turn/stream_input.rs
// └── crates/jcode-tui/src/tui/app/turn.rs
use super::*;
pub(super) enum StreamInput {
    Continue,
    Cancel,
    Interleave,
}

impl App {
    pub(super) fn handle_turn_input(
        &mut self,
        event: Option<std::io::Result<Event>>,
        response: &mut TurnResponse,
        status_spinner_renderer: &mut run_shell::StatusSpinnerRenderer,
        terminal: &mut DefaultTerminal,
    ) -> Result<StreamInput> {
        match event {
            Some(Ok(Event::Key(key))) => {
                let key = jcode_tui_core::korean_input::normalize_key_event(key);
                self.update_copy_badge_key_event(key);
                self.observe_voice_key_release(&key);
                if !self.handle_voice_key_event(&key)
                    && matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat)
                {
                    let scroll_only =
                        super::super::input::is_scroll_only_key(self, key.code, key.modifiers);
                    let _ = self.handle_key_press_event(key);
                    // Check for cancel request
                    if self.cancel_requested {
                        self.cancel_requested = false;
                        self.interleave_message = None;
                        self.pending_soft_interrupts.clear();
                        self.pending_soft_interrupt_requests.clear();
                        // Save partial assistant response before clearing
                        response.tool_calls.extend(response.pending_tools.drain());
                        if !response.text_content.is_empty() || !response.tool_calls.is_empty() {
                            let mut content_blocks = Vec::new();
                            if !response.text_content.is_empty() {
                                content_blocks.push(ContentBlock::Text {
                                    text: format!(
                                        "{}\n\n[generation interrupted by user]",
                                        response.text_content
                                    ),
                                    cache_control: None,
                                });
                            }
                            crate::message::push_reasoning_blocks(
                                &mut content_blocks,
                                &response.provider_name,
                                &response.reasoning_content,
                                Some(&response.reasoning_signature),
                                response.store_reasoning_content,
                            );
                            if response.store_reasoning_content {
                                content_blocks
                                    .extend(response.openai_reasoning_items.iter().cloned());
                            }
                            for tc in &response.tool_calls {
                                content_blocks.push(tc.to_tool_use_block());
                            }
                            if !content_blocks.is_empty() {
                                let content_clone = content_blocks.clone();
                                self.add_provider_message(Message {
                                    role: Role::Assistant,
                                    content: content_blocks.into(),
                                    timestamp: Some(chrono::Utc::now()),
                                    tool_duration_ms: None,
                                });
                                self.session.add_message(Role::Assistant, content_clone);
                                let _ = self.session.save();
                            }
                            // Flush buffer and show partial response
                            let ops = self.stream_buffer.flush();
                            self.apply_stream_ops(ops);
                            if !self.streaming.streaming_text.is_empty() {
                                let content = self.take_streaming_text();
                                let content = self.collapse_reasoning_for_commit(content);
                                if !content.trim().is_empty() {
                                    self.push_display_message(DisplayMessage {
                                        role: "assistant".to_string(),
                                        content,
                                        tool_calls: response
                                            .tool_calls
                                            .iter()
                                            .map(|t| t.name.clone())
                                            .collect(),
                                        duration_secs: self.display_turn_duration_secs(),
                                        title: None,
                                        tool_data: None,
                                    });
                                }
                            }
                        }
                        self.clear_streaming_render_state();
                        self.stream_buffer.clear();
                        self.streaming_tool_calls.clear();
                        self.schedule_queued_dispatch_after_interrupt();
                        self.push_display_message(DisplayMessage::system("Interrupted"));
                        return Ok(StreamInput::Cancel);
                    }
                    // Check for interleave request (Shift+Enter)
                    if let Some(interleave_msg) = self.interleave_message.take() {
                        // Save partial assistant response if any
                        if !response.text_content.is_empty()
                            || !response.tool_calls.is_empty()
                            || !response.pending_tools.is_empty()
                        {
                            // Complete any pending tool
                            response.tool_calls.extend(response.pending_tools.drain());
                            // Build content blocks for partial response
                            let mut content_blocks = Vec::new();
                            if !response.text_content.is_empty() {
                                content_blocks.push(ContentBlock::Text {
                                    text: response.text_content.clone(),
                                    cache_control: None,
                                });
                            }
                            crate::message::push_reasoning_blocks(
                                &mut content_blocks,
                                &response.provider_name,
                                &response.reasoning_content,
                                Some(&response.reasoning_signature),
                                response.store_reasoning_content,
                            );
                            if response.store_reasoning_content {
                                content_blocks
                                    .extend(response.openai_reasoning_items.iter().cloned());
                            }
                            for tc in &response.tool_calls {
                                content_blocks.push(tc.to_tool_use_block());
                            }
                            // Add partial assistant response to messages
                            if !content_blocks.is_empty() {
                                self.add_provider_message(Message {
                                    role: Role::Assistant,
                                    content: content_blocks.into(),
                                    timestamp: Some(chrono::Utc::now()),
                                    tool_duration_ms: None,
                                });
                            }
                            // Add display message for partial response
                            if !self.streaming.streaming_text.is_empty() {
                                let content = self.take_streaming_text();
                                let content = self.collapse_reasoning_for_commit(content);
                                if !content.trim().is_empty() {
                                    self.push_display_message(DisplayMessage {
                                        role: "assistant".to_string(),
                                        content,
                                        tool_calls: response
                                            .tool_calls
                                            .iter()
                                            .map(|t| t.name.clone())
                                            .collect(),
                                        duration_secs: None,
                                        title: None,
                                        tool_data: None,
                                    });
                                }
                            }
                        }
                        // Add user's interleaved message
                        self.add_provider_message(Message::user(&interleave_msg));
                        self.push_display_message(DisplayMessage {
                            role: "user".to_string(),
                            content: interleave_msg,
                            tool_calls: vec![],
                            duration_secs: None,
                            title: None,
                            tool_data: None,
                        });
                        // Clear streaming state and continue with new turn
                        self.clear_streaming_render_state();
                        self.streaming_tool_calls.clear();
                        self.stream_buffer = StreamBuffer::new();
                        response.reasoning_content.clear();
                        // Continue to next iteration of outer loop (new API call)
                        return Ok(StreamInput::Interleave);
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
                // Track focus state mid-stream so unfocused
                // animations and feature unlocks react to the
                // user clicking back into the terminal. Without
                // this arm the focus-in byte leaks into the
                // catch-all and the app stays stuck in
                // "unfocused" mode for the rest of the stream.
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
                // Never propagate Err out of the streaming event
                // loop; a transient ConPTY sync error during a
                // focus event used to crash the tokio task and
                // shut the runtime down. Log and keep going.
                crate::logging::warn(&format!(
                    "tui: transient event-stream error during stream: {error}"
                ));
            }
            _ => {}
        }
        Ok(StreamInput::Continue)
    }
}

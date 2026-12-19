// Purpose: Handle terminal input while a local turn waits for the provider stream to open.
// Invariants: An interrupt clears pending interleaves and streaming state before breaking, and event-stream errors stay nonfatal.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/turn/api_wait_input.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-tui-core/src/korean_input.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/input/events.rs
// ├── crates/jcode-tui/src/tui/app/input/followups.rs
// ├── crates/jcode-tui/src/tui/app/input/paste_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/input/redraw.rs
// ├── crates/jcode-tui/src/tui/app/input/shortcuts.rs
// ├── crates/jcode-tui/src/tui/app/input/streaming.rs
// ├── crates/jcode-tui/src/tui/app/navigation/mouse.rs
// ├── crates/jcode-tui/src/tui/app/run_shell.rs
// ├── crates/jcode-tui/src/tui/app/run_shell/repaint.rs
// ├── crates/jcode-tui/src/tui/app/spinner_ticker.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/voice_input.rs
// ├── crates/jcode-tui/src/tui/terminal_modes.rs
// ├── external: anyhow [runtime]
// ├── external: crossterm [runtime]
// └── external: ratatui [runtime]
use super::*;
use std::ops::ControlFlow;

impl App {
    /// Breaks when the user interrupted the turn before the stream opened.
    pub(super) fn handle_api_wait_input(
        &mut self,
        event: Option<std::io::Result<Event>>,
        terminal: &mut DefaultTerminal,
        status_spinner_renderer: &mut run_shell::StatusSpinnerRenderer,
        status_spinner_interval: &mut spinner_ticker::SpinnerTicker,
    ) -> Result<ControlFlow<()>> {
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
                    if self.cancel_requested {
                        self.cancel_requested = false;
                        self.interleave_message = None;
                        self.pending_soft_interrupts.clear();
                        self.pending_soft_interrupt_requests.clear();
                        self.clear_streaming_render_state();
                        self.stream_buffer.clear();
                        self.streaming_tool_calls.clear();
                        self.schedule_queued_dispatch_after_interrupt();
                        self.push_display_message(DisplayMessage::system("Interrupted"));
                        return Ok(ControlFlow::Break(()));
                    }
                    if !scroll_only {
                        status_spinner_renderer.draw_full(self, terminal)?;
                        run_shell::reset_status_spinner_interval(status_spinner_interval, self);
                    }
                }
            }
            Some(Ok(Event::Paste(text))) => {
                self.handle_paste(text);
                status_spinner_renderer.draw_full(self, terminal)?;
                run_shell::reset_status_spinner_interval(status_spinner_interval, self);
            }
            Some(Ok(Event::FocusGained)) => {
                // Track focus state during the API wait so unfocused
                // animations and feature unlocks behave the same as
                // in the primary handler. Without this arm the
                // terminal's focus-in byte leaks into the catch-all
                // and the app stays stuck in "unfocused" mode.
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
                        run_shell::reset_status_spinner_interval(status_spinner_interval, self);
                    }
                }
            }
            Some(Ok(Event::Resize(_, _))) => {
                if self.should_redraw_after_resize() {
                    status_spinner_renderer.draw_full(self, terminal)?;
                    run_shell::reset_status_spinner_interval(status_spinner_interval, self);
                }
            }
            Some(Err(error)) => {
                // Never propagate Err out of the event loop; a
                // transient ConPTY sync error during a focus event
                // used to crash the tokio task and shut the runtime
                // down. Log and keep going.
                crate::logging::warn(&format!(
                    "tui: transient event-stream error during api wait: {error}"
                ));
            }
            _ => {}
        }
        Ok(ControlFlow::Continue(()))
    }
}

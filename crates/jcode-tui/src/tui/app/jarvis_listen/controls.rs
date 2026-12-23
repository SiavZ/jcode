// Purpose: Toggle microphone pause or request another initialization attempt.
// Invariants: Report a missing or failed status channel without claiming a successful toggle.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/jarvis_listen/controls.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/jarvis_listen.rs
// ├── crates/jcode-tui/src/tui/app/jarvis_status.rs
// └── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/jarvis_listen/controls.rs
// └── crates/jcode-tui/src/tui/app/jarvis_listen.rs
use super::*;

impl App {
    pub(in crate::tui::app) fn toggle_always_listening(&mut self) {
        if self.jarvis_listener.failed {
            let notice = self.jarvis_listener.request_retry();
            self.set_status_notice(notice);
        } else if let Some(status) = &self.jarvis_listener.status {
            let paused = !status.paused();
            match status.set_paused(paused) {
                Ok(()) => self.set_status_notice(if paused {
                    "Jarvis microphone paused"
                } else {
                    "Jarvis microphone resuming"
                }),
                Err(error) => self.push_display_message(DisplayMessage::error(format!(
                    "Could not toggle Jarvis microphone: {error}"
                ))),
            }
        } else {
            self.set_status_notice("Always-on voice is not ready. Check the startup error.");
        }
    }
}

// Purpose: Flush a pending session write at a turn boundary.
// Invariants: Clear the pending flag only after a successful save and log failures for retry.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/input/session_save.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/session/persistence/save.rs
// ├── crates/jcode-base/src/session/record.rs
// └── crates/jcode-tui/src/tui/app.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/input/session_save.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// └── crates/jcode-tui/src/tui/app/turn.rs
use super::App;

impl App {
    pub(in crate::tui::app) fn flush_pending_session_save(&mut self) {
        if !self.session_save_pending {
            return;
        }

        match self.session.save() {
            Ok(()) => {
                self.session_save_pending = false;
            }
            Err(error) => {
                crate::logging::warn(&format!(
                    "Failed to persist pending session save for {}: {}",
                    self.session.id, error
                ));
            }
        }
    }
}

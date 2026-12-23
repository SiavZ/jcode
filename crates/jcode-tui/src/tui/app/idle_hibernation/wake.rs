// Purpose: Wake on user or display activity and invalidate the saved idle frame.
// Invariants: Leave the triggering event and draft untouched and request history only for an evicted transcript.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/idle_hibernation/wake.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/idle_hibernation.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/idle_hibernation/wake.rs
// ├── crates/jcode-tui/src/tui/app/idle_hibernation.rs
// └── crates/jcode-tui/src/tui/app/idle_hibernation/lifecycle.rs
use super::*;

impl App {
    /// Runs before handling the original event. It never consumes or rewrites
    /// that event and never touches the draft, cursor, scroll or session state.
    #[track_caller]
    pub(in crate::tui::app) fn wake_idle_hibernation(&mut self) {
        if self.idle_hibernation.pending || self.idle_hibernation.frame.is_some() {
            let caller = std::panic::Location::caller();
            self.wake_idle_hibernation_for(&format!("{}:{}", caller.file(), caller.line()));
        } else {
            self.idle_hibernation.last_busy = Instant::now();
        }
    }

    pub(in crate::tui::app) fn wake_idle_hibernation_for(&mut self, reason: &str) {
        self.idle_hibernation.last_busy = Instant::now();
        if self.idle_hibernation.pending || self.idle_hibernation.frame.is_some() {
            self.idle_hibernation.last_wake_reason = Some(reason.to_string());
        }
        if self.idle_hibernation.frame.take().is_some() {
            self.idle_hibernation.wake_count += 1;
            if std::mem::take(&mut self.idle_hibernation.transcript_dropped) {
                self.idle_hibernation.history_reload_needed = true;
            }
            crate::logging::info(&format!("TUI hibernation wake: {reason}"));
            self.idle_hibernation.notice.clear();
            // Images and prepared frames were discarded, so repaint all cells
            // once, without an intervening terminal clear/flicker.
            self.force_full_repaint = true;
        }
        self.idle_hibernation.pending = false;
        self.idle_hibernation.measure_after_frame = false;
        self.idle_hibernation.notice_dirty = false;
    }
}

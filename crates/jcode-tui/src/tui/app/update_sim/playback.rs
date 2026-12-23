// Purpose: Start or restart the simulated update sequence from an ordinary TUI session.
// Invariants: Clear prior simulated messages on restart and leave installed binaries untouched.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/update_sim/playback.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/update_sim.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/update_sim/playback.rs
// └── crates/jcode-tui/src/tui/app/update_sim.rs
use super::super::App;
use super::*;

impl App {
    /// Start from the normal TUI and autoplay the same status transitions used by
    /// a real background update. No updater, download, install, or reload runs.
    pub fn start_update_simulator_on_launch(&mut self) {
        self.onboarding_flow = None;
        self.onboarding_startup_checked = true;
        self.onboarding_preview_mode = false;
        self.update_sim = Some(UpdateSimulator {
            started_at: Instant::now(),
            stage: 0,
        });
        self.set_status_notice("Update simulator · waiting for update signal...");
        self.force_full_redraw = true;
    }

    pub(in crate::tui::app) fn restart_update_simulator(&mut self) {
        self.remove_simulated_update_messages();
        self.start_update_simulator_on_launch();
    }

    fn remove_simulated_update_messages(&mut self) {
        let before = self.display_messages.len();
        self.display_messages.retain(|message| {
            message.title.as_deref() != Some("Updating jcode")
                && !message.content.starts_with("Update simulator complete")
        });
        if self.display_messages.len() != before {
            self.bump_display_messages_version();
        }
        self.background_client_action = None;
        self.pending_background_client_reload = None;
    }
}

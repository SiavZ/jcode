// Purpose: Advance the simulated update based on elapsed time and present status changes.
// Invariants: Emit only the next eligible stage and finish without reloading the client.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/update_sim/progress.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-build-meta/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_maintenance.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/update_sim.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/update_sim/progress.rs
// └── crates/jcode-tui/src/tui/app/update_sim.rs
use super::super::App;
use crate::bus::UpdateStatus;
use crate::tui::DisplayMessage;
use std::time::Duration;

impl App {
    /// Advance the preview from the regular TUI tick. Delays are intentionally
    /// long enough to see and critique each production UI state.
    pub(in crate::tui::app) fn progress_update_simulator(&mut self) -> bool {
        let Some(sim) = self.update_sim.as_mut() else {
            return false;
        };
        let elapsed = sim.started_at.elapsed();
        let next_stage = match sim.stage {
            0 if elapsed >= Duration::from_millis(1200) => 1,
            1 if elapsed >= Duration::from_millis(2600) => 2,
            2 if elapsed >= Duration::from_millis(3900) => 3,
            3 if elapsed >= Duration::from_millis(5200) => 4,
            4 if elapsed >= Duration::from_millis(6500) => 5,
            5 if elapsed >= Duration::from_millis(8000) => 6,
            6 if elapsed >= Duration::from_millis(9800) => 7,
            7 if elapsed >= Duration::from_millis(11800) => 8,
            _ => return false,
        };
        sim.stage = next_stage;

        let version = "v99.0.0-simulated".to_string();
        match next_stage {
            1 => self.handle_update_status(UpdateStatus::Available {
                current: jcode_build_meta::version().to_string(),
                latest: version,
            }),
            2 => self.handle_update_status(UpdateStatus::Downloading {
                version,
                downloaded: 8 * 1_048_576,
                total: Some(100 * 1_048_576),
            }),
            3 => self.handle_update_status(UpdateStatus::Downloading {
                version,
                downloaded: 37 * 1_048_576,
                total: Some(100 * 1_048_576),
            }),
            4 => self.handle_update_status(UpdateStatus::Downloading {
                version,
                downloaded: 76 * 1_048_576,
                total: Some(100 * 1_048_576),
            }),
            5 => self.handle_update_status(UpdateStatus::Downloading {
                version,
                downloaded: 100 * 1_048_576,
                total: Some(100 * 1_048_576),
            }),
            6 => self.handle_update_status(UpdateStatus::Installing { version }),
            7 => self.handle_update_status(UpdateStatus::Installed { version }),
            8 => {
                self.handle_update_status(UpdateStatus::UpToDate);
                self.set_status_notice("Update simulator complete · restart successful");
                self.push_display_message(DisplayMessage::system(
                    "Update simulator complete. This is the post-restart TUI; no files were changed. Press Alt+_ to replay."
                        .to_string(),
                ));
                self.update_sim = None;
            }
            _ => {}
        }
        true
    }
}

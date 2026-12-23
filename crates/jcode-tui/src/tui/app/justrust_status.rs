// Purpose: Refresh Justrust status for the active client session and directory.
// Invariants: Exclude laptop telemetry when connected over SSH.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/justrust_status.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/justrust_status.rs
// └── crates/jcode-tui/src/tui/mod.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/justrust_status.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/local.rs
// └── crates/jcode-tui/src/tui/app/remote/tick.rs
use super::App;

impl App {
    pub(super) fn refresh_justrust_status(&mut self) -> bool {
        let session = self.active_client_session_id().map(str::to_owned);
        // The regular local-daemon client reads the same run files as Waybar.
        // SSH clients cannot attribute local laptop telemetry to the remote host.
        self.justrust_status.refresh(
            session.as_deref(),
            self.session.working_dir.as_deref(),
            !crate::tui::is_ssh_remote(),
        )
    }
}

// Purpose: Mark server startup and stage an initial model request.
// Invariants: Record the phase timestamp and defer to a pending startup account selection.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tui_lifecycle_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app.rs
// └── crates/jcode-tui/src/tui/app/runtime_types.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/tui_lifecycle_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/connection_header.rs
// └── crates/jcode-tui/src/tui/app/tui_lifecycle.rs
// Purpose: Keep tui lifecycle helpers in bounded source units.
impl App {
    /// Mark that a server was just spawned - run_remote will retry initial connection
    /// instead of failing fatally, allowing the TUI to show while the server starts.
    pub fn set_server_spawning(&mut self) {
        self.server_spawning = true;
        self.remote_startup_phase = Some(super::RemoteStartupPhase::StartingServer);
        self.remote_startup_phase_started = Some(Instant::now());
    }
}
impl App {

    /// Stage a CLI-requested model spec (`--provider`/`--model`) to apply once
    /// after connecting to an already-running shared server.
    pub fn set_initial_model_spec(&mut self, model_spec: String) {
        if self.pending_startup_accounts.is_none() {
            self.pending_initial_model_spec = Some(model_spec);
        }
    }
}

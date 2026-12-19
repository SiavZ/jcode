// Purpose: Define the rewind request state that App stores as a field.
// Invariants: Holds data only; rewind requests and restores stay in rewind.rs.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/rewind/state.rs
// ├── crates/jcode-session-types/src/rewind.rs
// └── external: std [runtime]
use crate::protocol::RewindMode;
use std::time::Instant;

#[derive(Default)]
pub(in crate::tui::app) struct RewindUiState {
    pub last_empty_escape: Option<Instant>,
    pub list_request: Option<(u64, String)>,
    pub restore_request: Option<(u64, String, RewindMode)>,
    /// A conversation restore completes only after its own History arrived.
    pub restore_history_received: bool,
    pub replaced_session: Option<String>,
    pub local_restore: Option<(String, RewindMode)>,
    pub local_provider_reset_pending: bool,
}

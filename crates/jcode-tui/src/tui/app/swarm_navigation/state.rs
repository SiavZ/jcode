// Purpose: Define the swarm navigation state that App stores as a field.
// Invariants: Holds data only; navigation stays in swarm_navigation.rs.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/swarm_navigation/state.rs
// └── none
#[derive(Default)]
pub(in crate::tui::app) struct SwarmNavigation {
    pub(super) connected: bool,
    // Keep the confirmed route until a return succeeds, including across reconnects.
    pub(super) return_to: Option<(String, String)>,
    pub(super) pending: Option<PendingNavigation>,
}

pub(super) struct PendingNavigation {
    pub(super) source: String,
    pub(super) target: String,
    pub(super) returning: bool,
}

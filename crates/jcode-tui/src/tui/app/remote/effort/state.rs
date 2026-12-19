// Purpose: Define the remote reasoning effort request state that App stores as a field.
// Invariants: Holds data only; requests and confirmations stay in remote/effort.rs.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/effort/state.rs
// └── none
#[derive(Default)]
pub(in crate::tui::app) struct RemoteEffortState {
    pub(super) confirmed_id: u64,
    pub(in crate::tui::app) requested: Option<(u64, String)>,
}

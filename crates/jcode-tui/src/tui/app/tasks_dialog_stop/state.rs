// Purpose: Define the task stop and native task snapshot state that App stores as a field.
// Invariants: Holds data only; requests and replies stay in tasks_dialog_stop.rs.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tasks_dialog_stop/state.rs
// ├── crates/jcode-provider-core/src/tasks.rs
// └── external: std [runtime]
use std::time::Instant;

type NativeTaskSnapshotReply = Result<Vec<jcode_provider_core::ProviderTask>, String>;

#[derive(Default)]
pub(in crate::tui::app) struct TaskStopState {
    pub(in crate::tui::app) native_tasks: Vec<jcode_provider_core::ProviderTask>,
    pub(super) native_pending: Option<u64>,
    pub(super) native_refresh: Option<Instant>,
    pub(super) native_owner: Option<String>,
    pub(super) local_native: Option<(String, std::sync::mpsc::Receiver<NativeTaskSnapshotReply>)>,
    pub(super) pending: Option<u64>,
    pub(super) local: Option<(String, std::sync::mpsc::Receiver<Result<(), String>>)>,
}

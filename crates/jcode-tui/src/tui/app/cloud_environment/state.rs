// Purpose: Define the cloud environment grant state that App stores as a field.
// Invariants: A grant allows callbacks only for its session before its deadline, and dropping it stops its tasks.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/cloud_environment/state.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[derive(Default)]
pub(in crate::tui::app) struct CloudEnvironment {
    pub(super) grant: Option<Grant>,
    // Kept across reconnects. Re-reading an updated lease cannot extend access.
    pub(super) deadline: Option<tokio::time::Instant>,
    pub(super) switched_away: bool,
}
pub(super) struct Grant {
    pub(super) session: String,
    pub(super) deadline: tokio::time::Instant,
    pub(super) live: Arc<AtomicBool>,
    pub(super) tasks: Vec<tokio::task::JoinHandle<()>>,
    // The timer revokes locally without sending a control request mid-turn.
    // Keep one idle cleanup due independently of the local live flag.
    pub(super) clear_after_idle: bool,
}
impl Grant {
    pub(super) fn allows(&self, expected: Option<&str>, callback: &str) -> bool {
        expected == Some(callback)
            && self.session == callback
            && self.live.load(Ordering::SeqCst)
            && tokio::time::Instant::now() < self.deadline
    }
}
impl Drop for Grant {
    fn drop(&mut self) {
        self.live.store(false, Ordering::SeqCst);
        for task in &self.tasks {
            task.abort();
        }
    }
}

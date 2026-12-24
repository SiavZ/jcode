// Purpose: Describe provider-managed background work and classify terminal task states.
// Invariants: A missing run ID defaults to empty. Completed, failed and stopped tasks are terminal.
// Outbound module/file tree:
// crates/jcode-provider-core/src/tasks.rs
// └── external: serde [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-core/src/tasks.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-tui/src/tui/app/tasks_dialog_stop/state.rs
// ├── crates/jcode-tui/src/tui/app/tasks_dialog_stop/tests.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/ui_tests/agent_footer.rs
// ├── crates/jcode-tui/src/tui/ui_tests/mod.rs
// └── crates/jcode-tui/src/tui/ui_tests/test_state.rs
//! Provider-owned tasks that cannot be represented as Jcode worker sessions.

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct ProviderTask {
    pub task_id: String,
    #[serde(default)]
    pub run_id: String,
    pub description: String,
    pub kind: String,
    pub status: String,
    pub output: String,
}

impl ProviderTask {
    pub fn is_running(&self) -> bool {
        !matches!(self.status.as_str(), "completed" | "failed" | "stopped")
    }
}

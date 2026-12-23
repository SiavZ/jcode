// Purpose: Remember completed todo assessments and timing per session.
// Invariants: Keep the original completion time across late assessment updates.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/todo_completion.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-tui/src/tui/app/todo_completion/report.rs
// ├── external: chrono [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/todo_completion.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/input/auto_poke.rs
// ├── crates/jcode-tui/src/tui/app/local.rs
// ├── crates/jcode-tui/src/tui/app/remote/tick.rs
// ├── crates/jcode-tui/src/tui/app/session_fields.rs
// ├── crates/jcode-tui/src/tui/app/tests/todo_completion.rs
// └── crates/jcode-tui/src/tui/app/todo_completion/report.rs
//! Display-only completion reports. Assessment weaknesses never enqueue work.

use std::time::Instant;

pub(super) const REPORT_TITLE: &str = "Todo completion";

#[derive(Default)]
pub(super) struct TodoCompletionReportState {
    session_id: Option<String>,
    fingerprint: Option<u64>,
    checked_at: Option<Instant>,
    observations: Vec<crate::todo::GateObservation>,
    /// When this completion cycle first finished. Late assessment writes
    /// update the report but keep this original time.
    completed_at: Option<chrono::DateTime<chrono::Utc>>,
}

mod report;

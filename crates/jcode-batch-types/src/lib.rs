// Purpose: Report running and ordered subcalls for a batch identified by session and parent tool call.
// Invariants: Omitted running and subcall lists default to empty. Completed counts include both success and failure.
// Outbound module/file tree:
// crates/jcode-batch-types/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// └── external: serde [runtime]
// Inbound consuming file tree:
// crates/jcode-batch-types/src/lib.rs
// ├── crates/jcode-base/src/bus/payloads.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── crates/jcode-protocol/src/wire/events/stream_events.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/session_picker/session_view.rs
// ├── crates/jcode-tui/src/tui/ui_input/batch_progress.rs
// ├── crates/jcode-tui/src/tui/ui_input/batch_progress_tests.rs
// ├── crates/jcode-tui/src/tui/ui_tests/mod.rs
// ├── crates/jcode-tui/src/tui/ui_tests/prepare.rs
// ├── crates/jcode-tui/src/tui/ui_tests/prepare/frame_layout.rs
// └── crates/jcode-tui/src/tui/ui_tests/test_state.rs
#![deny(unsafe_code)]
use jcode_message_types::ToolCall;
use serde::{Deserialize, Serialize};

/// Progress update from a running batch tool call
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BatchSubcallState {
    Running,
    Succeeded,
    Failed,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BatchSubcallProgress {
    pub index: usize,
    pub tool_call: ToolCall,
    pub state: BatchSubcallState,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BatchProgress {
    pub session_id: String,
    /// Parent tool_call_id of the batch call
    pub tool_call_id: String,
    /// Total number of sub-calls in this batch
    pub total: usize,
    /// Number of sub-calls that have completed (success or error)
    pub completed: usize,
    /// Name of the sub-call that just completed
    pub last_completed: Option<String>,
    /// Sub-calls that are currently still running
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub running: Vec<ToolCall>,
    /// Ordered per-subcall progress state for richer UI rendering
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subcalls: Vec<BatchSubcallProgress>,
}

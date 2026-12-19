// Purpose: Define the prompt history search and scope state that App stores as fields.
// Invariants: Holds data only; history loading, switching and search stay in prompt_history.rs.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/prompt_history/state.rs
// ├── crates/jcode-tui/src/tui/app/input_images/draft_types.rs
// └── crates/jcode-tui/src/tui/app/prompt_history_writer.rs
use super::writer::PromptHistoryWriter;
use crate::tui::app::input_images::InputUndoSnapshot;

/// State for the Ctrl+R reverse history search overlay.
#[derive(Debug, Clone, Default)]
pub(crate) struct PromptHistorySearchState {
    /// Current filter text typed into the overlay.
    pub(crate) query: String,
    /// Selected index into `matches` (0 = newest match).
    pub(crate) selected: usize,
    /// Matching prompts, newest first, refreshed on every query change.
    /// Empty until the user types a query (readline-style: no results are
    /// shown for an empty query).
    pub(crate) matches: Vec<String>,
    /// Input-line draft captured when the search opened, restored on cancel
    /// (Esc) or when the query stops matching anything.
    pub(in crate::tui::app) original_draft: InputUndoSnapshot,
}

/// Ownership is separate from the transcript because SessionId can arrive
/// before History replaces the previous session's displayed messages.
#[derive(Default)]
pub(in crate::tui::app) struct PromptHistoryScope {
    pub(super) session_id: Option<String>,
    pub(super) display_session_id: Option<String>,
    pub(super) display_is_backfill: bool,
    pub(super) sessions: std::collections::HashMap<String, (Vec<String>, u64)>,
    pub(super) loaded_revision: u64,
    pub(in crate::tui::app) switch_pending: bool,
    pub(in crate::tui::app) switch_request: Option<u64>,
    pub(in crate::tui::app) switch_target: Option<String>,
    pub(in crate::tui::app) switch_had_history: bool,
    pub(in crate::tui::app) history_identity_after: Option<u64>,
    pub(super) pending_submissions: Vec<String>,
    pub(in crate::tui::app) pending_peer_messages: Vec<(String, String)>,
    pub(super) writer: PromptHistoryWriter,
    #[cfg(test)]
    pub(in crate::tui::app) persistence_test_path: Option<std::path::PathBuf>,
    #[cfg(test)]
    pub(in crate::tui::app) persistence_test_enabled: bool,
}

// Purpose: Define the agent profile picker state that App stores as a field.
// Invariants: Holds data only; loading, editing and applying profiles stay in agent_profiles.rs.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/agent_profiles/state.rs
// ├── crates/jcode-tui/src/tui/inline_picker.rs
// └── external: serde [runtime]
use crate::tui::InlineInteractiveState;

#[derive(Clone, serde::Deserialize)]
pub(super) struct InstructionSource {
    pub(super) id: String,
    pub(super) kind: String,
    pub(super) label: String,
    pub(super) path: Option<String>,
    pub(super) available: bool,
    pub(super) included: bool,
    #[serde(skip)]
    pub(super) saved_snapshot: bool,
}

#[derive(Default)]
pub(in crate::tui::app) struct AgentProfileUi {
    pub(super) sources: Option<Vec<InstructionSource>>,
    pub(super) current: Option<String>,
    pub(super) notice: String,
    pub(super) draft: Option<ProfileDraft>,
    pub(super) apply_request_id: Option<u64>,
}

pub(super) struct ProfileDraft {
    pub(super) name: String,
    pub(super) editing_current: bool,
    pub(super) sources: Vec<InstructionSource>,
    pub(super) parent: InlineInteractiveState,
    pub(super) error: Option<String>,
}

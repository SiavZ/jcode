// Purpose: Define the ssh session navigation state that App stores as a field.
// Invariants: A switch is pending while a navigation or child request is unanswered.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/ssh_sessions/state.rs
// └── none
#[derive(Default)]
pub(in crate::tui::app) struct State {
    pub(super) back: Vec<String>,
    pub(super) navigation: Option<Navigation>,
    pub(super) child: Option<Child>,
    pub(super) ready_prompt: Option<String>,
}

impl State {
    pub(in crate::tui::app) fn is_switch_pending(&self) -> bool {
        self.navigation.is_some() || self.child.is_some()
    }
}

pub(super) struct Navigation {
    pub(super) request_id: u64,
    pub(super) target: String,
    pub(super) previous: Option<String>,
    pub(super) returning: bool,
    pub(super) prompt: Option<String>,
}

pub(super) struct Child {
    pub(super) request_id: u64,
    pub(super) prompt: Option<String>,
}

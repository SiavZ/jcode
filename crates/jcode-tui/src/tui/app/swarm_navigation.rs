// Purpose: Track pending parent and child navigation and confirm the return path on session identification.
// Invariants: A repeated source snapshot cannot confirm a target and unrelated destinations invalidate the return route.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/swarm_navigation.rs
// ├── crates/jcode-tui-core/src/keybind.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/swarm_navigation/actions.rs
// └── crates/jcode-tui/src/tui/app/swarm_navigation/state.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/swarm_navigation.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_switch.rs
// ├── crates/jcode-tui/src/tui/app/swarm_navigation/actions.rs
// └── crates/jcode-tui/src/tui/app/swarm_panel_key_tests.rs
//! confirm swarm session navigation before changing its return route.
use super::App;
mod actions;

mod state;
use state::PendingNavigation;
pub(super) use state::SwarmNavigation;

impl App {
    pub(super) fn swarm_navigation_pending(&self) -> bool {
        self.swarm_navigation.pending.is_some()
    }

    pub(super) fn cancel_pending_swarm_navigation(&mut self) {
        if let Some(pending) = self.swarm_navigation.pending.take() {
            self.workspace_client
                .discard_pending_resume_session(&pending.target);
        }
    }

    pub(super) fn prepare_swarm_navigation_resume(&mut self, target: &str) {
        if self
            .swarm_navigation
            .pending
            .as_ref()
            .is_some_and(|pending| pending.target != target)
        {
            self.cancel_pending_swarm_navigation();
        }
    }

    pub(super) fn observe_swarm_navigation_session(&mut self, session_id: &str) -> bool {
        let was_connected = std::mem::replace(&mut self.swarm_navigation.connected, true);
        if let Some(pending) = self.swarm_navigation.pending.take() {
            if session_id == pending.source && was_connected {
                self.swarm_navigation.pending = Some(pending);
                // A source catalog snapshot must not acknowledge the target switch.
                return false;
            }
            self.workspace_client
                .discard_pending_resume_session(&pending.target);
            if session_id == pending.target {
                self.swarm_navigation.return_to = if pending.returning {
                    None
                } else {
                    self.set_status_notice(format!(
                        "Swarm session · {} return to parent",
                        jcode_tui_core::keybind::alt_chord_lower("b")
                    ));
                    Some((pending.source, pending.target))
                };
                return true;
            }
        }
        if self
            .swarm_navigation
            .return_to
            .as_ref()
            .is_some_and(|(_, child)| child != session_id)
        {
            self.swarm_navigation.return_to = None;
        }
        true
    }
}

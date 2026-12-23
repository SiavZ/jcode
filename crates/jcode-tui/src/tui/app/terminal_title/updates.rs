// Purpose: Publish working state and throttle the terminal title while a turn is active.
// Invariants: Reset metrics on session switch and retain the last finished work duration.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/terminal_title/updates.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/terminal_title.rs
// ├── crates/jcode-tui/src/tui/herdr.rs
// ├── external: crossterm [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/terminal_title/updates.rs
// └── crates/jcode-tui/src/tui/app/terminal_title.rs
use super::super::{App, AppRuntimeMode};
use super::*;

impl App {
    /// Tell herdr (when running in a herdr pane) whether this client is
    /// working or idle and which session to resume. Tick-safe: unchanged
    /// state is a cheap comparison and reports are sent off-thread.
    pub(in crate::tui::app) fn sync_herdr_agent_state(&self) {
        if self.suppress_terminal_title_updates || self.runtime_mode != AppRuntimeMode::RemoteClient
        {
            return;
        }
        let state = if self.is_processing() {
            crate::tui::herdr::AgentState::Working
        } else {
            crate::tui::herdr::AgentState::Idle
        };
        crate::tui::herdr::sync(state, self.active_client_session_id());
    }

    pub(in crate::tui::app) fn set_terminal_title_base(&self, session_id: &str, base: String) {
        let mut state = self.terminal_title.borrow_mut();
        if state.session_id != session_id {
            *state = TerminalTitleState::default();
            state.session_id = session_id.to_owned();
        }
        state.base = base;
        state.last_refresh = None;
        drop(state);
        self.refresh_terminal_title_metrics();
    }

    /// Tick-safe: no filesystem access, transcript scans, or subprocesses.
    /// At most one OSC title update per second, and only if the text changed.
    pub(in crate::tui::app) fn refresh_terminal_title_metrics(&self) {
        if self.suppress_terminal_title_updates {
            return;
        }
        let mut state = self.terminal_title.borrow_mut();
        if state.base.is_empty()
            || state
                .last_refresh
                .is_some_and(|at| at.elapsed() < Duration::from_secs(1))
        {
            return;
        }
        state.last_refresh = Some(Instant::now());
        let active = self.is_processing();
        let work = if active {
            self.display_turn_duration_secs()
                .filter(|secs| secs.is_finite() && *secs >= 0.0)
                .map(Duration::from_secs_f32)
        } else {
            state.last_work
        };
        if active && work.is_some() {
            state.last_work = work;
        }
        let title = title_with_metrics(&state.base, self.display_edit_line_counts, work, active);
        if state.last_sent != title
            && crossterm::execute!(std::io::stdout(), crossterm::terminal::SetTitle(&title)).is_ok()
        {
            state.last_sent = title;
        }
    }
}

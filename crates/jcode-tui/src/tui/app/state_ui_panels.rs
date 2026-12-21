// Purpose: Compose side panel snapshots, refresh linked content and handle bookmark and layout toggles.
// Invariants: Retain focused synthetic pages during updates and resume tail following on explicit jumps.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/state_ui_panels.rs
// ├── crates/jcode-app-core/src/perf.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/bus/payloads.rs
// ├── crates/jcode-base/src/side_panel.rs
// ├── crates/jcode-side-panel-types/src/lib.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/navigation/chat.rs
// ├── crates/jcode-tui/src/tui/app/observe.rs
// ├── crates/jcode-tui/src/tui/app/split_view.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_panels_apply.rs
// ├── crates/jcode-tui/src/tui/app/todos_view.rs
// ├── crates/jcode-tui/src/tui/app/todos_view/panel.rs
// └── crates/jcode-tui/src/tui/connection.rs
use super::super::{observe, split_view, todos_view};
use super::*;

#[path = "state_ui_panels_apply.rs"]
mod apply;

impl App {
    /// Toggle scroll bookmark: stash current position and jump to bottom,
    /// or restore stashed position if already at bottom.
    pub(in crate::tui::app) fn toggle_scroll_bookmark(&mut self) {
        if let Some(saved) = self.scroll_bookmark.take() {
            // We have a bookmark - teleport back to it
            self.scroll_offset = saved;
            self.auto_scroll_paused = saved > 0;
            self.set_status_notice("📌 Returned to bookmark");
        } else if self.auto_scroll_paused && self.scroll_offset > 0 {
            // We're scrolled up - save position and jump to bottom
            self.scroll_bookmark = Some(self.scroll_offset);
            self.follow_chat_bottom();
            self.set_status_notice("📌 Bookmark set - press again to return");
        }
        // If already at bottom with no bookmark, do nothing
    }

    /// `scroll_to_bottom` hotkey / "Jump to bottom" pill: go to the live tail
    /// and resume auto-follow. Unlike the Ctrl+G bookmark this is one-way, so
    /// any stashed bookmark is dropped.
    pub(in crate::tui::app) fn jump_to_chat_bottom(&mut self) {
        self.scroll_bookmark = None;
        self.follow_chat_bottom();
    }

    pub(in crate::tui::app) fn follow_chat_bottom_for_typing(&mut self) {
        if !self.typing_scroll_lock {
            self.follow_chat_bottom();
        }
    }

    pub(in crate::tui::app) fn set_side_panel_snapshot(
        &mut self,
        snapshot: crate::side_panel::SidePanelSnapshot,
    ) {
        self.refresh_split_view_if_needed();
        let focus_split = self.split_view_enabled
            && self.side_panel.focused_page_id.as_deref() == Some(split_view::SPLIT_VIEW_PAGE_ID);
        let focus_observe = self.observe_mode_enabled
            && self.side_panel.focused_page_id.as_deref() == Some(observe::OBSERVE_PAGE_ID);
        let snapshot = if self.split_view_enabled {
            self.decorate_side_panel_with_split_view(snapshot, focus_split)
        } else {
            snapshot
        };
        let focus_todos = self.todos_view_enabled
            && self.side_panel.focused_page_id.as_deref() == Some(todos_view::TODOS_VIEW_PAGE_ID);
        let snapshot = if self.todos_view_enabled {
            self.decorate_side_panel_with_todos_view(snapshot, focus_todos)
        } else {
            snapshot
        };
        let snapshot = if self.observe_mode_enabled {
            self.decorate_side_panel_with_observe(snapshot, focus_observe)
        } else {
            snapshot
        };
        self.apply_side_panel_snapshot(snapshot);
    }

    pub(in crate::tui::app) fn refresh_side_panel_linked_content_if_due(&mut self) -> bool {
        if crate::tui::is_ssh_remote() {
            // Linked paths in server snapshots belong to the remote filesystem.
            return false;
        }
        let refresh_interval = crate::perf::tui_policy().linked_side_panel_refresh_interval;

        let should_refresh = self
            .side_panel
            .focused_page()
            .map(|page| page.source == crate::side_panel::SidePanelPageSource::LinkedFile)
            .unwrap_or(false);

        if !should_refresh {
            self.last_side_panel_refresh = None;
            return false;
        }

        let now = Instant::now();
        if self
            .last_side_panel_refresh
            .is_some_and(|last| now.duration_since(last) < refresh_interval)
        {
            return false;
        }

        self.last_side_panel_refresh = Some(now);
        let mut snapshot = self.side_panel.clone();
        let session_id = self.active_client_session_id().map(str::to_string);
        std::thread::spawn(move || {
            if crate::side_panel::refresh_linked_page_content(&mut snapshot, None)
                && let Some(session_id) = session_id
            {
                crate::bus::Bus::global().publish(crate::bus::BusEvent::SidePanelUpdated(
                    crate::bus::SidePanelUpdated {
                        session_id,
                        snapshot,
                    },
                ));
            }
        });

        false
    }

    pub(in crate::tui::app) fn toggle_typing_scroll_lock(&mut self) {
        self.typing_scroll_lock = !self.typing_scroll_lock;
        let status = if self.typing_scroll_lock {
            "Typing scroll lock: ON - typing stays at current chat position"
        } else {
            "Typing scroll lock: OFF - typing follows chat bottom"
        };
        self.set_status_notice(status);
    }

    pub(in crate::tui::app) fn toggle_centered_mode(&mut self) {
        self.set_centered(!self.centered);
        let mode = if self.centered {
            "Centered"
        } else {
            "Left-aligned"
        };
        self.set_status_notice(format!("Layout: {}", mode));
    }

    pub fn set_centered(&mut self, centered: bool) {
        self.centered = centered;
        if let Some(facts) = &mut self.replay_facts {
            facts.centered_override = Some(centered);
        }
        self.prewarm_focused_side_panel();
    }

    #[cfg(test)]
    pub(crate) fn set_remote_server_identity_for_tests(
        &mut self,
        name: Option<&str>,
        icon: Option<&str>,
        version: Option<&str>,
        session_id: Option<&str>,
    ) {
        self.is_remote = true;
        self.remote_server_short_name = name.map(str::to_string);
        self.remote_server_icon = icon.map(str::to_string);
        self.remote_server_version = version.map(str::to_string);
        self.remote_session_id = session_id.map(str::to_string);
    }

    /// Set the displayed remote connection type (e.g. "https/sse") for header
    /// tests. `None` clears it (unknown connection).
    #[cfg(test)]
    pub(crate) fn set_connection_type_for_tests(&mut self, connection_type: Option<&str>) {
        self.connection_type = connection_type.map(str::to_string);
    }
}

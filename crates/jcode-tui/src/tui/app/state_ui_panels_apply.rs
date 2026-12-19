// Purpose: Apply a side panel snapshot to App and prewarm the focused page.
// Invariants: A user dismissal survives content updates, and a focus change resets pane scroll and announces the new page.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/state_ui_panels_apply.rs
// ├── crates/jcode-side-panel-types/src/lib.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_runtime.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/idle_hibernation.rs
// ├── crates/jcode-tui/src/tui/app/navigation_diagram_fit.rs
// ├── crates/jcode-tui/src/tui/app/observe.rs
// ├── crates/jcode-tui/src/tui/app/runtime_memory.rs
// ├── crates/jcode-tui/src/tui/app/split_view.rs
// ├── crates/jcode-tui/src/tui/app/todos_view.rs
// ├── crates/jcode-tui/src/tui/mod_helpers_01.rs
// └── external: crossterm [runtime]
use super::*;

impl App {
    pub(in crate::tui::app) fn apply_side_panel_snapshot(
        &mut self,
        mut snapshot: crate::side_panel::SidePanelSnapshot,
    ) {
        // Local app panels refresh through this path too. Content updates must
        // not undo a user dismissal or replace the saved selection.
        if self.side_panel_user_hidden {
            snapshot.focused_page_id = None;
        }
        if snapshot != self.side_panel {
            self.wake_idle_hibernation();
        }
        let focused_before = self.side_panel.focused_page_id.clone();
        let focused_after = snapshot.focused_page_id.clone();
        let focused_changed = focused_before != focused_after;
        let focused_title_after = snapshot.focused_page().map(|page| page.title.clone());
        if let Some(focused_after) = focused_after.as_deref() {
            if focused_after != observe::OBSERVE_PAGE_ID {
                self.last_side_panel_focus_id = Some(focused_after.to_string());
            }
        } else if snapshot.pages.is_empty() {
            self.last_side_panel_focus_id = None;
        }
        self.last_side_panel_refresh = None;
        self.side_panel = snapshot;
        if self.side_panel.focused_page().is_none() {
            self.side_panel_fullscreen = false;
        }
        self.note_runtime_memory_event("side_panel_updated", "side_panel_snapshot_applied");
        if focused_changed {
            self.diff_pane_scroll = 0;
            self.diff_pane_scroll_x = 0;
            self.side_panel_image_zoom_percent = 100;
            self.diff_pane_auto_scroll = true;
        }
        if focused_changed {
            match (focused_after.as_deref(), focused_title_after.as_deref()) {
                (Some(split_view::SPLIT_VIEW_PAGE_ID), _) => self.set_status_notice("Split view"),
                (Some(todos_view::TODOS_VIEW_PAGE_ID), _) => self.set_status_notice("Todos"),
                (Some(observe::OBSERVE_PAGE_ID), _) => self.set_status_notice("Observe"),
                (Some("goals"), _) => self.set_status_notice("Goals"),
                (Some(id), Some(title)) if id.starts_with("goal.") => self.set_status_notice(title),
                _ => {}
            }
        }
        self.sync_diagram_fit_context();
        self.prewarm_focused_side_panel();
    }

    pub(super) fn prewarm_focused_side_panel(&self) {
        if self.idle_hibernation.frame.is_some() {
            return;
        }
        let Ok((terminal_width, terminal_height)) = crossterm::terminal::size() else {
            return;
        };
        let has_protocol = crate::tui::mermaid::protocol_type().is_some();
        let _ = crate::tui::prewarm_focused_side_panel(
            &self.side_panel,
            terminal_width,
            terminal_height,
            self.diagram_pane_ratio,
            has_protocol,
            self.centered,
        );
    }
}

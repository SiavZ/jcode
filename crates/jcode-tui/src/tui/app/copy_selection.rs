// Purpose: Track pane selection endpoints and copy transcript or viewport text.
// Invariants: Clamp selection points to existing pane lines and preserve the highlight on a failed copy.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/copy_selection.rs
// ├── crates/jcode-tui-core/src/copy_selection.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/copy_selection/keys.rs
// ├── crates/jcode-tui/src/tui/app/copy_selection/mouse.rs
// ├── crates/jcode-tui/src/tui/app/helpers/clipboard.rs
// ├── crates/jcode-tui/src/tui/app/navigation/chat.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── external: crossterm [runtime]
// └── external: unicode-width [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/copy_selection.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/copy_selection/keys.rs
// ├── crates/jcode-tui/src/tui/app/copy_selection/mouse.rs
// ├── crates/jcode-tui/src/tui/app/input/control_keys.rs
// ├── crates/jcode-tui/src/tui/app/input/modal.rs
// ├── crates/jcode-tui/src/tui/app/input/shortcuts.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events/overlays.rs
// ├── crates/jcode-tui/src/tui/app/rewind.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_copy_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_copy_selection/composer_autoscroll.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_copy_selection/composer_drag.rs
// ├── crates/jcode-tui/src/tui/app/tests/issue_497_copy_ctrl_c.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/badge_partial_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/math_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_01/drag_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_01/selection_bottom.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_01/selection_text.rs
// ├── crates/jcode-tui/src/tui/app/tests/todo_card/todo_hit_testing.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// └── crates/jcode-tui/src/tui/app/tui_state_presentation.rs
use super::App;
use crossterm::event::{KeyCode, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

mod keys;
mod mouse;

impl App {
    const COPY_VIEWPORT_CONTEXT_LINES: usize = 4;

    pub(super) fn enter_copy_selection_mode(&mut self) {
        self.copy_selection_mode = true;
        self.copy_selection_dragging = false;
        self.copy_selection_pending_anchor = None;
        self.diff_pane_focus = false;
        self.diagram_focus = false;
    }

    pub(super) fn exit_copy_selection_mode(&mut self) {
        self.copy_selection_mode = false;
        self.copy_selection_dragging = false;
        self.copy_selection_pending_anchor = None;
        self.copy_selection_anchor = None;
        self.copy_selection_cursor = None;
        self.copy_selection_goal_column = None;
        // A re-entered drag at the same pane and edge must not skip its nudge.
        self.copy_selection_edge_autoscroll = None;
        self.input_selection_scroll = None;
    }

    pub(super) fn toggle_copy_selection_mode(&mut self) {
        if self.copy_selection_mode {
            self.exit_copy_selection_mode();
        } else {
            self.enter_copy_selection_mode();
        }
    }

    pub(super) fn current_copy_selection_pane(&self) -> Option<crate::tui::CopySelectionPane> {
        self.copy_selection_cursor
            .or(self.copy_selection_anchor)
            .map(|point| point.pane)
    }

    pub(super) fn normalized_copy_selection(&self) -> Option<crate::tui::CopySelectionRange> {
        let anchor = self.copy_selection_anchor?;
        let cursor = self.copy_selection_cursor?;
        if anchor.pane != cursor.pane {
            return None;
        }
        if (anchor.abs_line, anchor.column) <= (cursor.abs_line, cursor.column) {
            Some(crate::tui::CopySelectionRange {
                start: anchor,
                end: cursor,
            })
        } else {
            Some(crate::tui::CopySelectionRange {
                start: cursor,
                end: anchor,
            })
        }
    }

    pub(super) fn current_copy_selection_text(&self) -> Option<String> {
        let range = self.normalized_copy_selection()?;
        crate::tui::ui::copy_selection_text(range)
    }

    fn line_text(pane: crate::tui::CopySelectionPane, abs_line: usize) -> Option<String> {
        match pane {
            crate::tui::CopySelectionPane::Chat => {
                crate::tui::ui::copy_viewport_line_text(abs_line)
            }
            crate::tui::CopySelectionPane::SidePane => {
                crate::tui::ui::side_pane_line_text(abs_line)
            }
            crate::tui::CopySelectionPane::Input => crate::tui::ui::input_pane_line_text(abs_line),
        }
    }

    fn line_width(pane: crate::tui::CopySelectionPane, abs_line: usize) -> Option<usize> {
        Self::line_text(pane, abs_line).map(|text| UnicodeWidthStr::width(text.as_str()))
    }

    fn line_count(pane: crate::tui::CopySelectionPane) -> Option<usize> {
        match pane {
            crate::tui::CopySelectionPane::Chat => crate::tui::ui::copy_viewport_line_count(),
            crate::tui::CopySelectionPane::SidePane => crate::tui::ui::side_pane_line_count(),
            crate::tui::CopySelectionPane::Input => crate::tui::ui::input_pane_line_count(),
        }
    }

    fn clamp_point(
        mut point: crate::tui::CopySelectionPoint,
    ) -> Option<crate::tui::CopySelectionPoint> {
        let line_count = Self::line_count(point.pane)?;
        if line_count == 0 {
            return None;
        }
        point.abs_line = point.abs_line.min(line_count.saturating_sub(1));
        point.column = point
            .column
            .min(Self::line_width(point.pane, point.abs_line).unwrap_or(0));
        Some(point)
    }

    fn preferred_copy_pane(&self) -> crate::tui::CopySelectionPane {
        self.current_copy_selection_pane()
            .or_else(|| {
                self.diff_pane_focus
                    .then_some(crate::tui::CopySelectionPane::SidePane)
            })
            .unwrap_or(crate::tui::CopySelectionPane::Chat)
    }

    fn first_visible_copy_point(
        pane: crate::tui::CopySelectionPane,
    ) -> Option<crate::tui::CopySelectionPoint> {
        crate::tui::ui::copy_pane_first_visible_point(pane)
    }

    fn default_copy_point(&self) -> Option<crate::tui::CopySelectionPoint> {
        self.copy_selection_cursor
            .or(self.copy_selection_anchor)
            .and_then(Self::clamp_point)
            .or_else(|| Self::first_visible_copy_point(self.preferred_copy_pane()))
            .or_else(|| Self::first_visible_copy_point(crate::tui::CopySelectionPane::Chat))
            .or_else(|| Self::first_visible_copy_point(crate::tui::CopySelectionPane::SidePane))
    }

    fn note_copy_selection_activity(&mut self, pane: crate::tui::CopySelectionPane) {
        match pane {
            crate::tui::CopySelectionPane::Chat => {
                self.pause_chat_auto_scroll();
            }
            crate::tui::CopySelectionPane::SidePane => {
                self.diff_pane_auto_scroll = false;
            }
            // The composer has no auto-scroll to pause; selecting the text
            // being typed must not disturb the transcript view.
            crate::tui::CopySelectionPane::Input => {}
        }
    }

    fn collapse_selection_to(&mut self, point: crate::tui::CopySelectionPoint) {
        self.note_copy_selection_activity(point.pane);
        self.copy_selection_anchor = Some(point);
        self.copy_selection_cursor = Some(point);
        self.copy_selection_goal_column = Some(point.column);
    }

    fn extend_selection_to(&mut self, point: crate::tui::CopySelectionPoint) {
        self.note_copy_selection_activity(point.pane);
        if self.copy_selection_anchor.is_none()
            || self
                .copy_selection_anchor
                .is_some_and(|anchor| anchor.pane != point.pane)
        {
            self.copy_selection_anchor = Some(point);
        }
        self.copy_selection_cursor = Some(point);
        self.copy_selection_goal_column = Some(point.column);
    }

    fn update_selection_with_point(&mut self, point: crate::tui::CopySelectionPoint, extend: bool) {
        let Some(point) = Self::clamp_point(point) else {
            return;
        };
        if extend {
            self.extend_selection_to(point);
        } else {
            self.collapse_selection_to(point);
        }
    }

    pub(super) fn select_all_in_copy_mode(&mut self) -> bool {
        let pane = self
            .default_copy_point()
            .map(|point| point.pane)
            .unwrap_or_else(|| self.preferred_copy_pane());
        let Some(line_count) = Self::line_count(pane) else {
            return false;
        };
        if line_count == 0 {
            return false;
        }
        self.copy_selection_anchor = Some(crate::tui::CopySelectionPoint {
            pane,
            abs_line: 0,
            column: 0,
        });
        let last_line = line_count - 1;
        let end_point = crate::tui::CopySelectionPoint {
            pane,
            abs_line: last_line,
            column: Self::line_width(pane, last_line).unwrap_or(0),
        };
        self.copy_selection_cursor = Some(end_point);
        self.copy_selection_goal_column = Some(end_point.column);
        self.note_copy_selection_activity(pane);
        true
    }

    pub(super) fn select_chat_viewport_context(&mut self) -> bool {
        let (visible_start, visible_end) = match crate::tui::ui::copy_viewport_visible_range() {
            Some(range) => range,
            None => return false,
        };
        let Some(line_count) = crate::tui::ui::copy_viewport_line_count() else {
            return false;
        };
        if line_count == 0 || visible_start >= visible_end {
            return false;
        }

        let context = Self::COPY_VIEWPORT_CONTEXT_LINES;
        let start_line = visible_start.saturating_sub(context);
        let end_line = visible_end
            .saturating_add(context)
            .saturating_sub(1)
            .min(line_count.saturating_sub(1));

        self.copy_selection_anchor = Some(crate::tui::CopySelectionPoint {
            pane: crate::tui::CopySelectionPane::Chat,
            abs_line: start_line,
            column: 0,
        });
        let end_point = crate::tui::CopySelectionPoint {
            pane: crate::tui::CopySelectionPane::Chat,
            abs_line: end_line,
            column: crate::tui::ui::copy_viewport_line_text(end_line)
                .map(|text| UnicodeWidthStr::width(text.as_str()))
                .unwrap_or(0),
        };
        self.copy_selection_cursor = Some(end_point);
        self.copy_selection_goal_column = Some(end_point.column);
        self.note_copy_selection_activity(crate::tui::CopySelectionPane::Chat);
        true
    }

    pub(super) fn copy_chat_viewport_context_to_clipboard(&mut self) -> bool {
        self.copy_chat_viewport_context_to_clipboard_with(super::helpers::copy_to_clipboard)
    }

    pub(super) fn copy_chat_viewport_context_to_clipboard_with<F>(&mut self, copy_text: F) -> bool
    where
        F: FnOnce(&str) -> bool,
    {
        if !self.select_chat_viewport_context() {
            self.set_status_notice("Nothing visible to copy");
            self.exit_copy_selection_mode();
            return false;
        }

        let text = self.current_copy_selection_text().unwrap_or_default();
        if text.is_empty() {
            self.set_status_notice("Nothing visible to copy");
            self.exit_copy_selection_mode();
            return false;
        }

        let success = copy_text(&text);
        if success {
            self.set_status_notice("Copied viewport context");
        } else {
            self.set_status_notice("Failed to copy viewport context");
        }
        self.exit_copy_selection_mode();
        success
    }

    pub(super) fn copy_current_selection_to_clipboard(&mut self) -> bool {
        self.copy_current_selection_to_clipboard_with(super::helpers::copy_to_clipboard)
    }

    pub(super) fn copy_current_selection_to_clipboard_with<F>(&mut self, copy_text: F) -> bool
    where
        F: FnOnce(&str) -> bool,
    {
        let text = self.current_copy_selection_text().unwrap_or_default();
        if text.is_empty() {
            self.set_status_notice("Selection is empty");
            return false;
        }
        let success = copy_text(&text);
        if success {
            self.set_status_notice("Copied selection");
            self.exit_copy_selection_mode();
        } else {
            self.set_status_notice("Failed to copy selection");
        }
        success
    }

    /// Copy a mouse-drag selection without clearing its visual highlight.
    ///
    /// Drag-to-copy is intentionally browser-like: the clipboard is updated on
    /// release, but the selected text remains visibly selected until the next
    /// click. Clearing it immediately made successful selections look
    /// as though they had failed, especially for short or precise drags.
    fn copy_current_selection_preserving_highlight<F>(&mut self, copy_text: F) -> bool
    where
        F: FnOnce(&str) -> bool,
    {
        let text = self.current_copy_selection_text().unwrap_or_default();
        if text.is_empty() {
            self.set_status_notice("Selection is empty");
            return false;
        }

        let success = copy_text(&text);
        self.copy_selection_mode = false;
        self.copy_selection_dragging = false;
        self.copy_selection_pending_anchor = None;
        self.copy_selection_edge_autoscroll = None;
        self.set_status_notice(if success {
            "Copied selection · highlight remains visible"
        } else {
            "Failed to copy selection"
        });
        success
    }
}

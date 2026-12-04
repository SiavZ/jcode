//! Purpose: record mouse scroll transitions for the existing diagnostics.
use super::*;

impl App {
    pub(super) fn log_mouse_scroll_trace(
        &self,
        mouse: MouseEvent,
        decision: &str,
        scroll_only: bool,
        before: Option<&MouseScrollTraceState>,
    ) {
        let after = MouseScrollTraceState::capture(self);
        let before_summary = before
            .map(MouseScrollTraceState::summary)
            .unwrap_or_else(|| "unrecorded".to_string());
        let changed = before.is_some_and(|before| before != &after);
        let layout = crate::tui::ui::last_layout_snapshot();
        let over_messages = layout.as_ref().is_some_and(|layout| {
            crate::tui::layout_utils::point_in_rect(mouse.column, mouse.row, layout.messages_area)
        });
        let over_diagram = layout
            .as_ref()
            .and_then(|layout| layout.diagram_area)
            .is_some_and(|area| {
                crate::tui::layout_utils::point_in_rect(mouse.column, mouse.row, area)
            });
        let over_diff = layout
            .as_ref()
            .and_then(|layout| layout.diff_pane_area)
            .is_some_and(|area| {
                crate::tui::layout_utils::point_in_rect(mouse.column, mouse.row, area)
            });

        crate::logging::event_info(
            "TUI_MOUSE_SCROLL",
            [
                ("kind", format!("{:?}", mouse.kind)),
                ("column", mouse.column.to_string()),
                ("row", mouse.row.to_string()),
                ("modifiers", format!("{:?}", mouse.modifiers)),
                ("decision", decision.to_string()),
                ("scroll_only", scroll_only.to_string()),
                ("changed", changed.to_string()),
                ("over_messages", over_messages.to_string()),
                ("over_diagram", over_diagram.to_string()),
                ("over_diff", over_diff.to_string()),
                (
                    "side_panel_visible",
                    self.side_panel.focused_page().is_some().to_string(),
                ),
                ("before", before_summary),
                ("after", after.summary()),
            ],
        );
    }
}

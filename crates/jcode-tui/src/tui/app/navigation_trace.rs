// Purpose: Capture scroll state and record event decisions with before and after geometry.
// Invariants: Gate trace collection on the environment setting and report changed state separately from redraw intent.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/navigation_trace.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/layout_utils.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// └── external: crossterm [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/navigation_trace.rs
// ├── crates/jcode-tui/src/tui/app/navigation.rs
// ├── crates/jcode-tui/src/tui/app/navigation/mouse.rs
// └── crates/jcode-tui/src/tui/app/navigation/wheel.rs
//! Record mouse scroll transitions for the existing diagnostics.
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct MouseScrollTraceState {
    chat_offset: usize,
    auto_scroll_paused: bool,
    mouse_queue: i16,
    mouse_target: Option<MouseScrollTarget>,
    diff_offset: usize,
    diff_auto_scroll: bool,
    diagram_focus: bool,
    diagram_x: i32,
    diagram_y: i32,
    diagram_zoom: u8,
    help_scroll: Option<usize>,
    changelog_scroll: Option<usize>,
}

impl MouseScrollTraceState {
    pub(super) fn capture(app: &App) -> Self {
        Self {
            chat_offset: app.scroll_offset,
            auto_scroll_paused: app.auto_scroll_paused,
            mouse_queue: app.mouse_scroll_queue,
            mouse_target: app.mouse_scroll_target,
            diff_offset: app.diff_pane_scroll,
            diff_auto_scroll: app.diff_pane_auto_scroll,
            diagram_focus: app.diagram_focus,
            diagram_x: app.diagram_scroll_x,
            diagram_y: app.diagram_scroll_y,
            diagram_zoom: app.diagram_zoom,
            help_scroll: app.help_scroll,
            changelog_scroll: app.changelog_scroll,
        }
    }

    pub(super) fn summary(&self) -> String {
        format!(
            "chat={} auto={} queue={} target={:?} diff={} diff_auto={} diagram_focus={} diagram=({},{} @ {}%) help={:?} changelog={:?}",
            self.chat_offset,
            self.auto_scroll_paused,
            self.mouse_queue,
            self.mouse_target,
            self.diff_offset,
            self.diff_auto_scroll,
            self.diagram_focus,
            self.diagram_x,
            self.diagram_y,
            self.diagram_zoom,
            self.help_scroll,
            self.changelog_scroll,
        )
    }
}

pub(super) fn tui_mouse_scroll_trace_enabled() -> bool {
    jcode_env::var_os("JCODE_TUI_SCROLL_TRACE").is_some()
}

pub(super) fn is_mouse_scroll_kind(kind: MouseEventKind) -> bool {
    matches!(
        kind,
        MouseEventKind::ScrollUp
            | MouseEventKind::ScrollDown
            | MouseEventKind::ScrollLeft
            | MouseEventKind::ScrollRight
    )
}

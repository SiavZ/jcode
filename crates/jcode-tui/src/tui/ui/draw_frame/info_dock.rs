// Purpose: Reserve and draw the info column to the right of the transcript.
// Invariants: Column position and width depend only on the terminal size and content, never on scrolling or input.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui/draw_frame/info_dock.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-tui/src/tui/info_widget_data.rs
// ├── crates/jcode-tui/src/tui/info_widget_dock.rs
// ├── crates/jcode-tui/src/tui/info_widget_state.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// └── external: ratatui [runtime]
use super::*;

/// Docked info column: reserve a fixed column on the right of the
/// transcript so the info box never covers chat text and never moves with
/// scrolling or streaming. The transcript wraps to the remaining width.
/// Its rows still span the full chat column (status, input and the rest of
/// the chrome are unchanged).
pub(super) fn reserve_info_dock(
    app: &dyn TuiState,
    panes: &PaneLayout,
) -> (Option<info_widget::InfoWidgetData>, u16) {
    let PaneLayout {
        swarm_page_active,
        chat_area,
        diagram_area,
        diff_pane_area,
        ..
    } = *panes;
    let dock_data = (crate::config::config().display.info_widget_layout
        == crate::config::InfoWidgetLayout::Dock
        && app.info_widget_overlays_enabled()
        && info_widget::is_enabled()
        && !swarm_page_active
        && diff_pane_area.is_none()
        && diagram_area.is_none())
    .then(|| app.info_widget_data())
    .filter(|data| !data.is_empty());
    let info_dock_width = dock_data
        .as_ref()
        .and_then(|data| info_widget::dock_width(data, chat_area.width))
        .unwrap_or(0);
    (dock_data, info_dock_width)
}

/// Docked info box. Its top edge sits a third of the way down the chat
/// column and it grows downward, pulled up only near the status line. Its
/// position and width depend only on the terminal size; its height on its
/// own content. Never on the scroll position, streaming, or the input.
pub(super) fn draw_info_dock(
    frame: &mut Frame,
    chat_area: Rect,
    status_y: u16,
    dock_data: Option<&info_widget::InfoWidgetData>,
    info_dock_width: u16,
    show_donut: bool,
) {
    let dock_rect = dock_data.filter(|_| info_dock_width > 0).and_then(|data| {
        let column = Rect {
            x: chat_area.x + chat_area.width - info_dock_width,
            y: chat_area.y,
            width: info_dock_width,
            height: chat_area.height,
        };
        info_widget::dock_rect(
            column,
            status_y,
            info_widget::dock_height(data, info_dock_width),
        )
    });
    if let (Some(rect), Some(data)) = (dock_rect, dock_data)
        && !show_donut
    {
        info_widget::render_dock(frame, rect, data);
    }
}

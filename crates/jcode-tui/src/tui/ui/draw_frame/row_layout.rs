// Purpose: Split the chat column into its rows and size the todo band and cloud card space.
// Invariants: Row order and indexes are fixed, because the drawing stages address rows by index.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui/draw_frame/row_layout.rs
// ├── crates/jcode-tui-render/src/chrome.rs
// ├── crates/jcode-tui/src/tui/info_widget_content.rs
// ├── crates/jcode-tui/src/tui/info_widget_data.rs
// ├── crates/jcode-tui/src/tui/info_widget_selection.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/ui_viewport_todo_band.rs
// ├── external: ratatui [runtime]
// └── external: std [runtime]
use super::*;

/// Prepare the pinned todo band at the width the transcript was wrapped to.
pub(super) fn reserve_pinned_todo_band(
    app: &dyn TuiState,
    chat_area: Rect,
    info_dock_width: u16,
    chat_scrollbar_visible: bool,
    fixed_height: u16,
    agent_footer_height: u16,
) -> viewport::PinnedTodoBand {
    let available_height = chat_area.height;
    let width = chat_area
        .width
        .saturating_sub(info_dock_width)
        .saturating_sub(u16::from(chat_scrollbar_visible));
    let width = width.saturating_sub(left_aligned_content_inset(width, app.centered_mode()));
    viewport::pinned_todo_band(
        app,
        width,
        available_height.saturating_sub(fixed_height),
        agent_footer_height,
    )
}

/// Rows the cloud card stack needs beside a short transcript.
pub(super) fn cloud_card_stack_height(
    widget_data: &info_widget::InfoWidgetData,
    available_height: u16,
    fixed_height: u16,
) -> u16 {
    [
        info_widget::WidgetKind::Overview,
        info_widget::WidgetKind::CloudVm,
        info_widget::WidgetKind::CloudDirectories,
    ]
    .into_iter()
    .map(|kind| info_widget::calculate_widget_height(kind, widget_data, 40, available_height))
    .fold(0u16, u16::saturating_add)
    // Placement reserves breathing room around the card stack.
    .saturating_add(8)
    .min(available_height.saturating_sub(fixed_height))
}

/// Heights of the rows stacked in the chat column.
pub(super) struct RowHeights {
    pub(super) messages: u16,
    pub(super) notification: u16,
    pub(super) inline_block: u16,
    pub(super) inline_ui_gap: u16,
    pub(super) input: u16,
    pub(super) agent_footer: u16,
    pub(super) overscroll: u16,
    pub(super) donut: u16,
}

/// Layout: messages (includes header), queued, status, notification, inline UI, gap, input, donut
/// All vertical chunks are within the chat_area (left column).
pub(super) fn split_chat_rows(
    chat_area: Rect,
    use_packed: bool,
    heights: RowHeights,
) -> std::rc::Rc<[Rect]> {
    let RowHeights {
        messages: messages_height,
        notification: notification_height,
        inline_block: inline_block_height,
        inline_ui_gap: inline_ui_gap_height,
        input: input_height,
        agent_footer: agent_footer_height,
        overscroll: overscroll_height,
        donut: donut_height,
    } = heights;
    Layout::default()
        .direction(Direction::Vertical)
        .constraints(if use_packed {
            vec![
                Constraint::Length(messages_height), // 0 Messages (exact height)
                Constraint::Length(0),               // 1 Retired queue row
                Constraint::Length(0),               // 2 Retired swarm strip slot
                Constraint::Length(1),               // 3 Status line
                Constraint::Length(notification_height), // 4 Notification line
                Constraint::Length(inline_block_height), // 5 Inline UI
                Constraint::Length(inline_ui_gap_height), // 6 Inline UI/input spacing
                Constraint::Length(input_height),    // 7 Input
                Constraint::Length(agent_footer_height), // 8 Agents beneath input
                Constraint::Length(overscroll_height), // 9 Overscroll status line
                Constraint::Length(donut_height),    // 10 Donut animation
            ]
        } else {
            vec![
                Constraint::Min(3),                       // 0 Messages (scrollable)
                Constraint::Length(0),                    // 1 Retired queue row
                Constraint::Length(0),                    // 2 Retired swarm strip slot
                Constraint::Length(1),                    // 3 Status line
                Constraint::Length(notification_height),  // 4 Notification line
                Constraint::Length(inline_block_height),  // 5 Inline UI
                Constraint::Length(inline_ui_gap_height), // 6 Inline UI/input spacing
                Constraint::Length(input_height),         // 7 Input
                Constraint::Length(agent_footer_height),  // 8 Agents beneath input
                Constraint::Length(overscroll_height),    // 9 Overscroll status line
                Constraint::Length(donut_height),         // 10 Donut animation
            ]
        })
        .split(chat_area)
}

/// Split the composer chunk into its input area and the queued-prompt rows.
pub(super) fn split_composer_row(composer: Rect, rows: &InputRows) -> (Rect, Rect) {
    let InputRows {
        queue_hint,
        queue_row_height,
        input_width,
        hint_line_height,
        composer_height,
        ..
    } = *rows;
    // Keep the composer visible even when the queue exceeds the viewport.
    let queue_row_height = queue_row_height.min(composer.height.saturating_sub(composer_height));
    let input_area = Rect {
        y: composer.y + queue_row_height,
        height: composer.height.saturating_sub(queue_row_height),
        width: input_width,
        ..composer
    };
    let shared_row = queue_hint.is_some() && input_area.height > hint_line_height;
    let queue_area = Rect::new(
        composer.x,
        composer.y,
        input_width,
        queue_row_height + u16::from(shared_row),
    );
    (input_area, queue_area)
}

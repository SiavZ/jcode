// Purpose: Measure and draw the status, notification, inline, composer, agent, overscroll and animation rows.
// Invariants: Measured heights equal the rows drawn. The status and overscroll rows always take one row each.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui/draw_frame/chrome_rows.rs
// ├── crates/jcode-tui-visual-debug/src/capture.rs
// ├── crates/jcode-tui/src/tui/redraw_schedule.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/ui_animations.rs
// ├── crates/jcode-tui/src/tui/ui_inline.rs
// ├── crates/jcode-tui/src/tui/ui_input/composer_rendering.rs
// ├── crates/jcode-tui/src/tui/ui_input/notification_area.rs
// ├── crates/jcode-tui/src/tui/ui_input/overscroll_status.rs
// ├── crates/jcode-tui/src/tui/ui_input/queued_messages.rs
// ├── crates/jcode-tui/src/tui/ui_input_status_rendering.rs
// └── external: ratatui [runtime]
use super::*;
use crate::tui::ui::inline_ui::draw_inline_ui;

/// Rows below the transcript other than the composer.
pub(super) struct ChromeRows {
    pub(super) show_donut: bool,
    pub(super) donut_height: u16,
    pub(super) notification_height: u16,
    pub(super) overscroll_height: u16,
    /// Every row the transcript cannot use.
    pub(super) fixed_height: u16,
    agent_footer: Vec<Line<'static>>,
    pub(super) agent_footer_height: u16,
}

pub(super) fn measure_chrome_rows(
    app: &dyn TuiState,
    chat_area: Rect,
    rows: &InputRows,
    onboarding_welcome: bool,
    swarm_page_active: bool,
) -> ChromeRows {
    let InputRows {
        dialog_height,
        inline_block_height,
        inline_ui_gap_height,
        input_height,
        ..
    } = *rows;
    let show_donut = !onboarding_welcome && crate::tui::idle_donut_active(app);
    let donut_height: u16 = idle_donut_reserved_height(show_donut, input_height);
    let notification_height =
        input_ui::notification_height(app, chat_area.width).min(chat_area.height.saturating_sub(4));
    // Session status line (dir, branch, context, provider, model), always
    // pinned directly below the input line.
    let overscroll_height: u16 = 1;
    let fixed_height = 1
        + notification_height
        + inline_block_height
        + inline_ui_gap_height
        + input_height
        + overscroll_height
        + donut_height;
    let footer_budget = if dialog_height.is_some() || swarm_page_active {
        0
    } else {
        chat_area
            .height
            .saturating_sub(fixed_height.saturating_add(3))
            .min(agent_footer::MAX_ROWS as u16) as usize
    };
    let agent_footer = agent_footer::lines(app, chat_area.width, footer_budget);
    let agent_footer_height = agent_footer.len() as u16;
    let fixed_height = fixed_height + agent_footer_height;
    ChromeRows {
        show_donut,
        donut_height,
        notification_height,
        overscroll_height,
        fixed_height,
        agent_footer,
        agent_footer_height,
    }
}

/// Draw every chat-column row below the transcript, top to bottom.
pub(super) fn draw_chrome_rows(
    frame: &mut Frame,
    app: &dyn TuiState,
    chunks: &[Rect],
    (input_area, queue_area): (Rect, Rect),
    rows: InputRows,
    chrome: ChromeRows,
    debug_capture: &mut Option<FrameCaptureBuilder>,
) {
    let InputRows {
        pending_count,
        user_count,
        queue_hint,
        replay_banner,
        inline_block_height,
        blocker_lines,
        blocker_height,
        ..
    } = rows;
    let ChromeRows {
        donut_height,
        notification_height,
        overscroll_height,
        agent_footer,
        agent_footer_height,
        ..
    } = chrome;
    if let Some(capture) = debug_capture.as_mut() {
        capture.render_order.push("draw_status".to_string());
    }
    input_ui::draw_status(frame, app, chunks[3], pending_count);
    if notification_height > 0 {
        input_ui::draw_notification(frame, app, chunks[4]);
    }
    if let Some(capture) = debug_capture.as_mut() {
        capture.render_order.push("draw_input".to_string());
    }
    // Draw inline UI if active
    if inline_block_height > 0 {
        draw_inline_ui(frame, app, chunks[5]);
    }

    if blocker_height > 0 {
        frame.render_widget(Paragraph::new(blocker_lines), chunks[6]);
    }

    let _input_cursor = if let Some(dialog) = app.dialog() {
        dialog.render(frame, chunks[7]);
        None
    } else if let Some(rows) = replay_banner {
        frame.render_widget(Paragraph::new(rows), input_area);
        None
    } else {
        Some(input_ui::draw_input(
            frame,
            app,
            input_area,
            user_count + pending_count + 1,
            debug_capture,
        ))
    };
    if queue_area.height > 0 {
        if let Some(capture) = debug_capture.as_mut() {
            capture.render_order.push("draw_queued".to_string());
        }
        input_ui::draw_queued_aligned(
            frame,
            app,
            queue_area,
            user_count + 1,
            Alignment::Left,
            queue_hint.unwrap_or(0),
        );
    }

    if agent_footer_height > 0 {
        frame.render_widget(Paragraph::new(agent_footer), chunks[8]);
    }
    if overscroll_height > 0 {
        input_ui::draw_overscroll_status(frame, app, chunks[9]);
    }

    if donut_height > 0 {
        animations::draw_idle_animation(frame, app, chunks[10]);
    }
}

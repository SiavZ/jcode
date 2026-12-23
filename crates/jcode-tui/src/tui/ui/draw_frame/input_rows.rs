// Purpose: Measure the queue, hint, dialog, blocker and input rows before the transcript is prepared.
// Invariants: Measure only, never draw. Heights use the final chat column width.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui/draw_frame/input_rows.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/ui/replay.rs
// ├── crates/jcode-tui/src/tui/ui_inline.rs
// ├── crates/jcode-tui/src/tui/ui_input/composer_metrics.rs
// ├── crates/jcode-tui/src/tui/ui_input/composer_rendering.rs
// ├── crates/jcode-tui/src/tui/ui_input/queued_messages.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_card.rs
// └── external: ratatui [runtime]
use super::*;
use crate::tui::ui::inline_ui::inline_ui_height;

/// Rows around the composer, measured before the transcript is laid out.
pub(super) struct InputRows {
    pub(super) pending_count: usize,
    pub(super) user_count: usize,
    pub(super) queue_hint: Option<u16>,
    pub(super) queue_row_height: u16,
    pub(super) input_width: u16,
    pub(super) replay_banner: Option<Vec<Line<'static>>>,
    pub(super) base_input_height: u16,
    pub(super) hint_line_height: u16,
    pub(super) dialog_height: Option<u16>,
    pub(super) inline_block_height: u16,
    pub(super) blocker_lines: Vec<Line<'static>>,
    pub(super) blocker_height: u16,
    pub(super) inline_ui_gap_height: u16,
    pub(super) composer_height: u16,
    pub(super) input_height: u16,
}

pub(super) fn measure_input_rows(app: &dyn TuiState, chat_area: Rect) -> InputRows {
    // Calculate pending messages (queued + interleave) for numbering and layout
    let pending_count = input_ui::pending_prompt_count(app);
    // When the composer shows a hint row, the queue preview takes the left of
    // that row (hint goes right), so the input keeps the full width.
    let queue_hint = if pending_count > 0 {
        input_ui::composer_text_hint(app).map(|(hint, _)| hint.trim().chars().count() as u16 + 2)
    } else {
        None
    };
    // The last preview can share the composer's hint row.
    let queue_row_height = pending_count
        .saturating_sub(usize::from(queue_hint.is_some()))
        .min(usize::from(chat_area.height)) as u16;
    let input_width = chat_area.width;

    // Count user messages to show next prompt number
    let next_prompt = input_ui::next_input_prompt_number(app);
    let user_count = next_prompt.saturating_sub(1);

    // Dashboard evidence belongs outside the scrollable transcript, in place
    // of the editable prompt. Reserve exactly the rows we will paint.
    let replay_banner = app
        .replay_snapshot()
        .map(|facts| replay::banner(facts, input_width));
    let (base_input_height, hint_line_height) = if let Some(rows) = &replay_banner {
        (rows.len() as u16, 0)
    } else {
        let lines =
            input_ui::wrapped_input_line_count(app, input_width, next_prompt + pending_count);
        (lines.min(10) as u16, input_ui::input_hint_line_height(app))
    };
    // An open `/mcp` or `/skills` dialog replaces the input and inline UI,
    // drawn under the transcript like Claude Code's. It grows with its
    // content, up to about two thirds of the screen.
    let dialog_height = app.dialog().map(|dialog| {
        let cap = (chat_area.height.saturating_mul(2) / 3).max(8);
        dialog.desired_height(chat_area.width).clamp(4, cap)
    });
    let inline_block_height: u16 = if dialog_height.is_some() {
        0
    } else {
        inline_ui_height(app)
    };
    let blocker_lines = messages::todo_blocker_footer(app.pinned_todos_payload(), chat_area.width);
    let blocker_height = blocker_lines
        .len()
        .min(usize::from(chat_area.height.saturating_sub(6))) as u16;
    let inline_ui_gap_height: u16 = blocker_height.max(if inline_block_height > 0 { 1 } else { 0 });
    let composer_height = base_input_height + hint_line_height;
    let input_height = dialog_height.unwrap_or(composer_height.saturating_add(queue_row_height));

    InputRows {
        pending_count,
        user_count,
        queue_hint,
        queue_row_height,
        input_width,
        replay_banner,
        base_input_height,
        hint_line_height,
        dialog_height,
        inline_block_height,
        blocker_lines,
        blocker_height,
        inline_ui_gap_height,
        composer_height,
        input_height,
    }
}

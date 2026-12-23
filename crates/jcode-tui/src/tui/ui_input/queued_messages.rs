// Purpose: List and draw prompts that are waiting to be sent.
// Invariants: Each queued prompt takes one row and is cut with an ellipsis.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_input/queued_messages.rs
// ├── crates/jcode-todo-policy/src/messages.rs
// ├── crates/jcode-tui-render/src/lib.rs
// ├── crates/jcode-tui-style/src/theme.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/ui_input/notification_spans.rs
// └── external: ratatui [runtime]
use super::super::{TuiState, asap_color, pending_color, queued_color, rainbow_prompt_color};
use super::notification_spans::normalize_repaint_sensitive_notice_text;
use ratatui::prelude::*;
use ratatui::widgets::Paragraph;

pub(in super::super) fn pending_prompt_count(app: &dyn TuiState) -> usize {
    let pending_count = if app.is_processing() {
        app.pending_soft_interrupts().len()
    } else {
        0
    };
    let interleave = app.is_processing()
        && app
            .interleave_message()
            .map(|msg| !msg.is_empty())
            .unwrap_or(false);
    app.queued_messages()
        .iter()
        .filter(|msg| !crate::todo::is_auto_poke_message(msg))
        .count()
        + app.queued_commands().len()
        + pending_count
        + if interleave { 1 } else { 0 }
}

pub(in super::super) fn pending_queue_preview(app: &dyn TuiState) -> Vec<String> {
    let mut previews = Vec::new();
    let mut push_preview = |indicator: &str, msg: &str| {
        let normalized = normalize_repaint_sensitive_notice_text(msg);
        let text = normalized.chars().take(100).collect::<String>();
        previews.push(format!("{indicator} {text}"));
    };
    if app.is_processing() {
        for msg in app.pending_soft_interrupts() {
            if !msg.is_empty() {
                push_preview("↻", msg);
            }
        }
        if let Some(msg) = app.interleave_message()
            && !msg.is_empty()
        {
            push_preview("⚡", msg);
        }
    }
    for msg in app.queued_commands() {
        push_preview("⏳", msg);
    }
    for msg in app
        .queued_messages()
        .iter()
        .filter(|msg| !crate::todo::is_auto_poke_message(msg))
    {
        push_preview("⏳", msg);
    }
    previews
}

#[cfg(test)]
pub(in super::super) fn draw_queued(
    frame: &mut Frame,
    app: &dyn TuiState,
    area: Rect,
    start_num: usize,
) {
    draw_queued_aligned(frame, app, area, start_num, Alignment::Right, 0);
}

pub(in super::super) fn draw_queued_aligned(
    frame: &mut Frame,
    app: &dyn TuiState,
    area: Rect,
    start_num: usize,
    alignment: Alignment,
    last_row_reserved: u16,
) {
    #[derive(Clone, Copy)]
    enum QueuedMsgType {
        Pending,
        Interleave,
        Queued,
    }
    let mut items: Vec<(QueuedMsgType, &str)> = Vec::new();
    if app.is_processing() {
        for msg in app.pending_soft_interrupts() {
            if !msg.is_empty() {
                items.push((QueuedMsgType::Pending, msg.as_str()));
            }
        }
        if let Some(msg) = app.interleave_message()
            && !msg.is_empty()
        {
            items.push((QueuedMsgType::Interleave, msg));
        }
    }
    for msg in app.queued_commands() {
        items.push((QueuedMsgType::Queued, msg.as_str()));
    }
    for msg in app
        .queued_messages()
        .iter()
        .filter(|msg| !crate::todo::is_auto_poke_message(msg))
    {
        items.push((QueuedMsgType::Queued, msg.as_str()));
    }

    let pending_count = items.len();
    let visible = pending_count.min(usize::from(area.height));
    for (index, (msg_type, msg)) in items.into_iter().enumerate().skip(pending_count - visible) {
        let row = (index - (pending_count - visible)) as u16;
        let width = if index + 1 == pending_count {
            area.width.saturating_sub(last_row_reserved)
        } else {
            area.width
        };
        let number = start_num + index;
        let normalized_msg = normalize_repaint_sensitive_notice_text(msg)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let distance = pending_count - index;
        let num_color = rainbow_prompt_color(distance);
        let (indicator, indicator_color, msg_color, dim) = match msg_type {
            QueuedMsgType::Pending => ("↻", pending_color(), pending_color(), false),
            QueuedMsgType::Interleave => ("⚡", asap_color(), asap_color(), false),
            QueuedMsgType::Queued => ("⏳", queued_color(), queued_color(), true),
        };
        let mut msg_style = Style::default().fg(msg_color);
        if dim {
            msg_style = msg_style.dim();
        }
        let preview = Line::from(vec![
            Span::styled(format!("{number} "), Style::default().fg(num_color)),
            Span::styled(indicator, Style::default().fg(indicator_color)),
            Span::raw(" "),
            Span::styled(normalized_msg, msg_style),
        ]);
        let line =
            jcode_tui_render::truncate_line_with_ellipsis_to_width(&preview, usize::from(width));
        frame.render_widget(
            Paragraph::new(line).alignment(alignment),
            Rect::new(area.x, area.y + row, width, 1),
        );
    }
}

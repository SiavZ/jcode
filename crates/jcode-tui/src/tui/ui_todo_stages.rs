// Purpose: Declare the stage and lane renderers and animate the live worker dots.
// Invariants: Cached lines hold a placeholder, so animation never invalidates the line cache.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_todo_stages.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_palette.rs
// ├── crates/jcode-tui/src/tui/ui_messages_todo_summary.rs
// ├── crates/jcode-tui/src/tui/ui_theme.rs
// ├── crates/jcode-tui/src/tui/ui_todo_stages/agents.rs
// ├── crates/jcode-tui/src/tui/ui_todo_stages/item_rows.rs
// ├── crates/jcode-tui/src/tui/ui_todo_stages/lane_heading.rs
// ├── crates/jcode-tui/src/tui/ui_todo_stages/lane_row.rs
// ├── crates/jcode-tui/src/tui/ui_todo_stages/lane_status.rs
// ├── crates/jcode-tui/src/tui/ui_todo_stages/phase_pips.rs
// ├── crates/jcode-tui/src/tui/ui_todo_stages_blocked.rs
// ├── crates/jcode-tui/src/tui/ui_todo_stages_stage_lines.rs
// └── crates/jcode-tui/src/tui/ui_todo_stages_tests.rs
//! Stage rows and swarm agent chips for todo cards.
//!
//! Layout comes from [`crate::todo::stages::stage_layout`], the same function
//! `run_plan` uses, so the card always matches execution order. The header row
//! labels each phase with its pips (`phase 1 ●●●  phase 2 ○○`). Below it each
//! lane (todo group) is one row: its worker's todo-status strip, its name,
//! then its coordinator todo titles left to right. If worker todos are not
//! available, the strip falls back to the coordinator items. Lanes run in
//! parallel within a phase, titles along a row in
//! sequence. No divider lines or rails. A list with no stages renders exactly
//! like a plain checklist.
//!
//! Agents are swarm workers linked through `TodoItem::assigned_to`. They are
//! shown as their session emoji (🦊, 🐑, ...) with a short live activity note.

use super::*;

#[path = "ui_todo_stages/agents.rs"]
mod agents;
pub(super) use agents::assign_gateway_icons;
pub(crate) use agents::{TodoCardAgent, agent_roster_spans};
use agents::{agent_state_mark, fallback_icon, is_live_status};

#[path = "ui_todo_stages/phase_pips.rs"]
mod phase_pips;
#[cfg(test)]
use phase_pips::pip_span;
use phase_pips::{
    current_stage, later_phase_color, phase_style, push_stage_pips, status_pip_span,
    todo_pip_status,
};
pub(super) use phase_pips::{ordered_layout, push_layout_pips};

#[path = "ui_todo_stages/lane_heading.rs"]
mod lane_heading;
pub(super) use lane_heading::work_rank;
use lane_heading::{
    activity_matches_title, agent_note, lane_agent_chip, lane_item_statuses, lane_live_agent,
    lane_name_spans, lane_strip_spans,
};

#[path = "ui_todo_stages/lane_row.rs"]
mod lane_row;
use lane_row::{lane_note_spans, lane_prerequisite_progress, lane_titles_spans};

#[path = "ui_todo_stages/lane_status.rs"]
mod lane_status;
use lane_status::push_lane_status_lines;
pub(super) use lane_status::push_lane_status_lines_below_rows;

#[path = "ui_todo_stages_stage_lines.rs"]
mod stage_lines;
#[cfg(test)]
pub(crate) use stage_lines::push_stage_lines;
pub(crate) use stage_lines::{StageLayout, push_ordered_stage_lines};

use unicode_width::UnicodeWidthStr;

fn is_done(todo: &crate::todo::TodoItem) -> bool {
    matches!(todo.status.as_str(), "completed" | "cancelled")
}

fn width_of(spans: &[Span<'static>]) -> usize {
    spans.iter().map(|span| span.content.width()).sum()
}

/// Placeholder written into cached card lines for a dot whose worker is live.
/// [`animate_lane_spinners`] swaps it for the current spinner frame on every
/// draw, so the line cache stays valid while the dot still moves. A narrow
/// one-cell glyph that is also a sensible static fallback (`◍`).
pub(crate) const LIVE_DOT_SENTINEL: &str = "\u{25CD}";

/// Replace live-dot placeholders with the wall-clock spinner frame. Cheap:
/// only lines that contain the placeholder are touched.
pub(crate) fn animate_lane_spinners(lines: &mut [Line<'static>]) {
    let elapsed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| (d.as_millis() % 10_000) as f32 / 1000.0)
        .unwrap_or(0.0);
    let glyph = super::super::activity_indicator(elapsed, 12.5);
    for line in lines {
        for span in &mut line.spans {
            if span.content.contains(LIVE_DOT_SENTINEL) {
                span.content = span.content.replace(LIVE_DOT_SENTINEL, glyph).into();
            }
        }
    }
}

/// Non-phased lanes show ownership once at the heading, never on each task.
pub(crate) fn render_group_header(
    label: &str,
    todos: &[&crate::todo::TodoItem],
    agents: &[TodoCardAgent],
    base_indent: &str,
    inner_width: usize,
) -> Line<'static> {
    let mut spans = vec![Span::styled(
        label.to_string(),
        Style::default().fg(todo_group_color()).bold(),
    )];
    let has_group = todos.iter().any(|todo| {
        todo.group
            .as_deref()
            .is_some_and(|group| !group.trim().is_empty())
    });
    if has_group {
        let (chip, _) = lane_agent_chip(todos, agents);
        if !chip.is_empty() {
            spans.push(Span::raw(" "));
            spans.extend(chip);
        }
    }
    spans.push(Span::raw("  "));
    let room = inner_width.saturating_sub(width_of(&spans));
    push_stage_pips(&mut spans, todos, room);
    if has_group {
        let note = lane_note_spans(todos, agents);
        if !note.is_empty() {
            spans.push(Span::raw("  "));
            spans.extend(note);
        }
    }
    todo_card_line(spans, base_indent, inner_width)
}

/// Grey out a span for a phase that has not started yet, keeping emoji intact.
fn dim_span(span: Span<'static>) -> Span<'static> {
    let style = span.style.fg(later_phase_color()).not_bold();
    Span::styled(span.content, style)
}

#[path = "ui_todo_stages/item_rows.rs"]
mod item_rows;
#[cfg(test)]
use item_rows::render_todo_item_line;
pub(crate) use item_rows::render_todo_item_line_with_background;
use item_rows::{todo_wait_note, truncate_to_width};

#[cfg(test)]
#[path = "ui_todo_stages_tests.rs"]
mod tests;

/// `⏸ phase 2 blocked` when the active phase has a lane whose worker failed:
/// later phases cannot start until it is retried or reassigned.
#[path = "ui_todo_stages_blocked.rs"]
mod blocked;
pub(super) use blocked::blocked_layout_spans;
#[cfg(test)]
use blocked::blocked_phase_spans;

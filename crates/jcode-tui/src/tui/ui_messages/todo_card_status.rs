// Purpose: Render status pips, stage headers and item lines of a todo card.
// Invariants: Pips never exceed the given width.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_messages/todo_card_status.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-tui-style/src/color.rs
// ├── crates/jcode-tui-style/src/theme.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_palette.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_payload.rs
// ├── crates/jcode-tui/src/tui/ui_messages_todo_summary.rs
// ├── crates/jcode-tui/src/tui/ui_todo_stages.rs
// └── crates/jcode-tui/src/tui/ui_todo_stages/item_rows.rs
use super::*;

pub(super) fn push_todo_status_pips<'a>(
    spans: &mut Vec<Span<'static>>,
    todos: impl IntoIterator<Item = &'a crate::todo::TodoItem>,
    max_pips: usize,
) {
    let todos: Vec<_> = todos.into_iter().collect();
    let self_active = todos
        .iter()
        .filter(|todo| {
            todo.status == "in_progress"
                && todo.assigned_to.as_deref() == Some("@self")
                && !crate::todo::todo_requires_user_auth(todo)
        })
        .count();
    let mut max_pips = max_pips;
    // The two-cell hand takes priority over ordinary progress at narrow widths.
    for _ in todos
        .iter()
        .filter(|todo| crate::todo::todo_requires_user_auth(todo))
    {
        if max_pips < 2 {
            break;
        }
        spans.push(Span::styled(
            "✋",
            Style::default().fg(todo_warning_color()),
        ));
        max_pips -= 2;
    }
    let (completed, in_progress, total) = todos
        .into_iter()
        .filter(|todo| !crate::todo::todo_requires_user_auth(todo))
        .fold((0usize, 0usize, 0usize), |counts, todo| {
            (
                counts.0 + usize::from(todo.status == "completed"),
                counts.1 + usize::from(todo.status == "in_progress"),
                counts.2 + 1,
            )
        });
    push_todo_count_pips(spans, completed, in_progress, self_active, total, max_pips);
}

pub(super) fn push_todo_count_pips(
    spans: &mut Vec<Span<'static>>,
    completed: usize,
    in_progress: usize,
    self_active: usize,
    total: usize,
    max_pips: usize,
) {
    if total == 0 || max_pips == 0 {
        return;
    }

    let (done_pips, active_pips, open_pips) = if total <= max_pips {
        (
            completed,
            in_progress,
            total.saturating_sub(completed + in_progress),
        )
    } else {
        let scale =
            |count: usize| ((count as f64 / total as f64) * max_pips as f64).round() as usize;
        let mut done = scale(completed);
        let mut active = scale(in_progress);
        if completed > 0 && done == 0 {
            done = 1;
        }
        if in_progress > 0 && active == 0 {
            active = 1;
        }
        done = done.min(max_pips);
        active = active.min(max_pips.saturating_sub(done));
        (done, active, max_pips.saturating_sub(done + active))
    };

    for _ in 0..done_pips {
        spans.push(Span::styled("●", Style::default().fg(rgb(100, 180, 100))));
    }
    let self_pips = if self_active == 0 || in_progress == 0 {
        0
    } else {
        (self_active * active_pips)
            .div_ceil(in_progress)
            .min(active_pips)
    };
    for _ in 0..self_pips {
        spans.push(Span::styled("●", Style::default().fg(rgb(255, 200, 100))));
    }
    for _ in self_pips..active_pips {
        spans.push(Span::styled("●", Style::default().fg(asap_color())));
    }
    for _ in 0..open_pips {
        spans.push(Span::styled("○", Style::default().fg(rgb(90, 90, 105))));
    }
}

/// Overall card header: progress pips (numbered per stage) plus the roster
/// of swarm agent emoji working on this list.
pub(super) fn render_todo_stage_status_header(
    todos: &[&crate::todo::TodoItem],
    agents: &[TodoCardAgent],
    stages: &[crate::todo::stages::TodoStage],
    base_indent: &str,
    inner_width: usize,
    show_agents: bool,
) -> Line<'static> {
    let mut spans = Vec::new();
    let roster = if show_agents {
        agent_roster_spans(todos, agents)
    } else {
        Vec::new()
    };
    let blocked = todo_stages::blocked_layout_spans(todos, agents, stages);
    let side: usize = roster
        .iter()
        .chain(blocked.iter())
        .map(|span| span.content.width())
        .sum();
    todo_stages::push_layout_pips(&mut spans, todos, stages, inner_width.saturating_sub(side));
    spans.extend(blocked);
    spans.extend(roster);
    todo_card_line(spans, base_indent, inner_width)
}

pub(super) fn push_todo_item_lines(
    lines: &mut Vec<Line<'static>>,
    todos: &[&crate::todo::TodoItem],
    agents: &[TodoCardAgent],
    background_tasks: &[TodoCardBackgroundTask],
    base_indent: &str,
    inner_width: usize,
) {
    for todo in todos {
        lines.push(render_todo_item_line_with_background(
            todo,
            agents,
            background_tasks,
            base_indent,
            inner_width,
        ));
    }
    todo_stages::push_lane_status_lines_below_rows(lines, todos, agents, base_indent, inner_width);
}

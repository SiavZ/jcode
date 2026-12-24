// Purpose: Draw the live status, wait or stop reason below a lane.
// Invariants: A stop reason comes before stale activity, and finished todos get no status line.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_todo_stages/lane_status.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-tui/src/tui/ui_messages_todo_summary.rs
// ├── crates/jcode-tui/src/tui/ui_todo_stages.rs
// ├── crates/jcode-tui/src/tui/ui_todo_stages/agents.rs
// └── crates/jcode-tui/src/tui/ui_todo_stages/item_rows.rs
use super::*;

/// Keep telemetry on its own bounded logical row instead of squeezing it into
/// the task title or duplicating a passive worker gallery beside the todo band.
pub(in crate::tui::ui::messages) fn push_lane_status_lines(
    lines: &mut Vec<Line<'static>>,
    todos: &[&crate::todo::TodoItem],
    agents: &[TodoCardAgent],
    indent: &str,
    width: usize,
) {
    push_lane_status_lines_inner(lines, todos, agents, indent, width, false);
}

/// Like [`push_lane_status_lines`], for callers that already render each todo
/// row: a waiting worker's reason is folded onto its row by
/// [`todo_wait_note`], so it does not get a second line here.
pub(in crate::tui::ui::messages) fn push_lane_status_lines_below_rows(
    lines: &mut Vec<Line<'static>>,
    todos: &[&crate::todo::TodoItem],
    agents: &[TodoCardAgent],
    indent: &str,
    width: usize,
) {
    push_lane_status_lines_inner(lines, todos, agents, indent, width, true);
}

fn push_lane_status_lines_inner(
    lines: &mut Vec<Line<'static>>,
    todos: &[&crate::todo::TodoItem],
    agents: &[TodoCardAgent],
    indent: &str,
    width: usize,
    fold_waiting: bool,
) {
    let mut seen = std::collections::HashSet::new();
    for todo in todos {
        if crate::todo::todo_requires_user_auth(todo) || is_done(todo) {
            continue; // Pause this item, not independent workers sharing its lane.
        }
        let Some(agent) = todo
            .assigned_to
            .as_deref()
            .and_then(|owner| agents.iter().find(|agent| agent.matches(owner)))
        else {
            continue;
        };
        if agent.live_status.is_none()
            && agent.activity.is_none()
            && agent.age_secs.is_none()
            && agent.wait_reason.is_none()
        {
            continue;
        }
        if agent.live_status.is_none() && (agent.status.is_empty() || todo.status != "in_progress")
        {
            continue;
        }
        if fold_waiting && todo_wait_note(todo, agents).is_some() {
            continue;
        }
        if !seen.insert(agent.session_id.as_str()) {
            continue;
        }
        let mut live =
            agent
                .live_status
                .clone()
                .unwrap_or_else(|| crate::protocol::SwarmLiveStatus {
                    phase: agent.status.clone(),
                    elapsed_ms: agent.age_secs.unwrap_or(0).saturating_mul(1000),
                    // Legacy activity is already displayed in the heading or task row.
                    tool_intent: None,
                    stop_reason: (!is_live_status(&agent.status))
                        .then(|| agent.activity.clone())
                        .flatten(),
                    ..Default::default()
                });
        if matches!(
            agent.status.as_str(),
            "completed" | "done" | "failed" | "crashed" | "stopped" | "cancelled"
        ) {
            live.phase = agent.status.clone();
            live.stop_reason = agent.activity.clone().or(live.stop_reason);
        } else if let Some(reason) = &agent.wait_reason {
            live.phase = "waiting".into();
            live.stop_reason = Some(reason.clone());
        } else if is_done(todo) && todos.iter().all(|todo| is_done(todo)) {
            live.phase = "completed".into();
            live.stop_reason = Some("lane completed".into());
        } else if !is_live_status(&agent.status) {
            live.phase = agent.status.clone();
            if live.stop_reason.is_none() {
                live.stop_reason = agent.activity.clone();
            }
        }
        // The lane heading already identifies the worker. Transport diagnostics
        // belong in its opened view, not repeated under every pinned lane.
        live.connection_type = None;
        if matches!(
            live.phase.as_str(),
            "running" | "running_tool" | "streaming" | "sending" | "thinking" | "connecting"
        ) {
            live.status_detail = None;
        }
        if live.tool_intent.as_deref().is_some_and(|intent| {
            todos
                .iter()
                .any(|todo| todo.content.trim() == intent.trim())
        }) {
            live.tool_intent = None;
        }
        let mut row = vec![Span::raw("  ")];
        row.extend(
            super::super::super::input_ui::live_processing_status_line(
                &live,
                agent.activity_age_secs.map(|age| age as f32),
                LIVE_DOT_SENTINEL,
            )
            .spans,
        );
        lines.push(todo_card_line(row, indent, width));
    }
}

// Purpose: Draw the status strip, worker chip and name of a lane.
// Invariants: A worker's own todos replace the coordinator items in its strip and are counted once.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_todo_stages/lane_heading.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-tui-render/src/lib.rs
// ├── crates/jcode-tui-style/src/color.rs
// ├── crates/jcode-tui/src/tui/ui_todo_stages.rs
// ├── crates/jcode-tui/src/tui/ui_todo_stages/agents.rs
// └── crates/jcode-tui/src/tui/ui_todo_stages/phase_pips.rs
use super::*;

pub(in crate::tui::ui::messages) fn work_rank(
    items: &[&crate::todo::TodoItem],
    agents: &[TodoCardAgent],
) -> u8 {
    let statuses = lane_item_statuses(items, agents);
    if statuses
        .iter()
        .any(|(s, live)| *live && *s == "in_progress")
        || lane_live_agent(items, agents).is_some()
    {
        0
    } else if statuses
        .iter()
        .any(|(s, _)| matches!(*s, "in_progress" | "self_in_progress"))
    {
        1
    } else {
        2
    }
}

/// Agent emoji (with failure marks) and the live activity of the lane's
/// running worker.
pub(super) fn lane_agent_chip(
    lane_todos: &[&crate::todo::TodoItem],
    agents: &[TodoCardAgent],
) -> (Vec<Span<'static>>, String) {
    let mut spans = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    let mut note = String::new();
    for todo in lane_todos {
        let Some(assigned) = todo
            .assigned_to
            .as_deref()
            .filter(|value| !value.trim().is_empty())
        else {
            continue;
        };
        if assigned == "@self" {
            if todo_pip_status(todo) == "self_in_progress" && !seen.iter().any(|key| key == "@self")
            {
                seen.push("@self".to_string());
                spans.push(Span::styled("you", Style::default().fg(rgb(255, 200, 100))));
            }
            continue;
        }
        let agent = agents.iter().find(|agent| agent.matches(assigned));
        let key = agent
            .map(|agent| agent.session_id.clone())
            .unwrap_or_else(|| assigned.to_string());
        if seen.contains(&key) {
            continue;
        }
        seen.push(key);
        spans.push(Span::raw(
            agent
                .map(TodoCardAgent::icon)
                .unwrap_or_else(|| fallback_icon(assigned)),
        ));
        if let Some(agent) = agent {
            if let Some((mark, color)) = agent_state_mark(&agent.status) {
                spans.push(Span::styled(mark, Style::default().fg(color)));
            }
            if note.is_empty() && todo.status == "in_progress" {
                note = agent_note(agent, lane_todos);
            }
        }
    }
    (spans, note)
}

pub(super) fn activity_matches_title(activity: &str, todos: &[&crate::todo::TodoItem]) -> bool {
    let normalized = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    let activity = normalized(activity);
    todos
        .iter()
        .any(|todo| activity == normalized(&todo.content))
}

pub(super) fn agent_note(agent: &TodoCardAgent, todos: &[&crate::todo::TodoItem]) -> String {
    let waiting = agent.status == "waiting";
    let mut note = if waiting {
        agent
            .wait_reason
            .clone()
            .unwrap_or_else(|| "waiting".into())
    } else {
        agent
            .activity
            .clone()
            .filter(|activity| !activity_matches_title(activity, todos))
            .unwrap_or_default()
    };
    let age = if waiting {
        agent.wait_age_secs
    } else {
        agent.age_secs
    };
    if let Some(age) = age.filter(|age| *age >= 2) {
        if !note.is_empty() {
            note.push_str(" · ");
        }
        note.push_str(&jcode_tui_render::swarm_gallery::humanize_age(age));
    }
    note
}

/// Group name (styled like its phase label) followed by the worker emoji.
pub(super) fn lane_name_spans(
    group: Option<&str>,
    style: Style,
    lane_todos: &[&crate::todo::TodoItem],
    agents: &[TodoCardAgent],
) -> Vec<Span<'static>> {
    let mut name = Vec::new();
    if let Some(group) = group {
        name.push(Span::styled(group.to_string(), style));
    }
    let (chip, _) = lane_agent_chip(lane_todos, agents);
    if !chip.is_empty() {
        if !name.is_empty() {
            name.push(Span::raw(" "));
        }
        name.extend(chip);
        // During startup the worker can be running before it picks a task.
        // Animate the owner, leaving all pending task dots untouched.
        if !lane_todos
            .iter()
            .any(|todo| todo_pip_status(todo) == "in_progress")
            && lane_live_agent(lane_todos, agents).is_some_and(|agent| agent.live_status.is_none())
        {
            name.push(Span::styled(LIVE_DOT_SENTINEL, style));
        }
    }
    name
}

pub(super) fn lane_item_statuses<'a>(
    lane_todos: &[&'a crate::todo::TodoItem],
    agents: &'a [TodoCardAgent],
) -> Vec<(&'a str, bool)> {
    let mut seen = std::collections::HashSet::new();
    let mut statuses = Vec::new();
    for todo in lane_todos {
        if matches!(todo_pip_status(todo), "blocked" | "requires_user_auth") {
            statuses.push((todo_pip_status(todo), false));
            continue;
        }
        let agent = todo
            .assigned_to
            .as_deref()
            .and_then(|key| agents.iter().find(|agent| agent.matches(key)))
            .filter(|agent| !agent.todo_statuses.is_empty());
        if let Some(agent) = agent {
            // Several coordinator todos may point at the same worker.
            if seen.insert(agent.session_id.as_str()) {
                statuses.extend(
                    agent
                        .todo_statuses
                        .iter()
                        .map(|status| (status.as_str(), is_live_status(&agent.status))),
                );
            }
        } else {
            statuses.push((
                todo_pip_status(todo),
                lane_live_agent(&[todo], agents).is_some(),
            ));
        }
    }
    statuses
}

/// One dot per worker todo, falling back to coordinator todos without a worker list.
pub(super) fn lane_strip_spans(
    statuses: &[(&str, bool)],
    strip_width: usize,
) -> Vec<Span<'static>> {
    let strip: Vec<Span<'static>> = statuses
        .iter()
        .map(|(status, live)| {
            let mut span = status_pip_span(status);
            if *live && *status == "in_progress" {
                span.content = LIVE_DOT_SENTINEL.into();
            }
            span
        })
        .collect();
    let mut strip =
        super::super::truncate_line_with_ellipsis_to_width(&Line::from(strip), strip_width).spans;
    strip.push(Span::raw(
        " ".repeat(strip_width.saturating_sub(width_of(&strip)) + 2),
    ));
    strip
}

/// The lane's live worker, if any (first assigned agent that is running).
pub(super) fn lane_live_agent<'a>(
    lane_todos: &[&crate::todo::TodoItem],
    agents: &'a [TodoCardAgent],
) -> Option<&'a TodoCardAgent> {
    lane_todos
        .iter()
        .filter(|todo| {
            todo_pip_status(todo) == "in_progress"
                || (todo_pip_status(todo) == "pending"
                    && todo
                        .assigned_to
                        .as_deref()
                        .is_some_and(|id| id.starts_with("gateway-swarm:::")))
        })
        .filter_map(|todo| todo.assigned_to.as_deref())
        .filter_map(|assigned| agents.iter().find(|agent| agent.matches(assigned)))
        .find(|agent| is_live_status(&agent.status))
}

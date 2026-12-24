// Purpose: Describe the swarm workers linked to todo items and draw their icons and states.
// Invariants: A gateway icon belongs to one lane, and a stopped worker shows no live activity.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_todo_stages/agents.rs
// ├── crates/jcode-base/src/id.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-tui-render/src/lib.rs
// ├── crates/jcode-tui-style/src/color.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_palette.rs
// ├── crates/jcode-tui/src/tui/ui_todo_stages.rs
// └── crates/jcode-tui/src/tui/ui_todo_stages/phase_pips.rs
use super::*;

/// Display-only snapshot of a swarm worker attached to the todo card payload.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct TodoCardAgent {
    pub session_id: String,
    #[serde(skip)]
    pub(crate) gateway_icon: Option<char>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live_status: Option<crate::protocol::SwarmLiveStatus>,
    /// Global swarm navigation digit, assigned by session id in display order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shortcut: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub status: String,
    /// Short live activity note (current tool intent or status detail).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub age_secs: Option<u64>,
    /// Seconds since the worker's last tool event or token.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity_age_secs: Option<u64>,
    /// Explicit scoped wait metadata, independent of todo intent history.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait_age_secs: Option<u64>,
    /// Ordered statuses of the worker's own todos, not the coordinator's lane tasks.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub todo_statuses: Vec<String>,
}

impl TodoCardAgent {
    pub(crate) fn from_member(member: &crate::protocol::SwarmMemberStatus) -> Self {
        let task_activity = member
            .todo_items
            .iter()
            .find(|item| item.status == "in_progress")
            .and_then(|item| {
                item.tool_intents
                    .iter()
                    .rev()
                    .find(|intent| intent.status == "running")
                    .or_else(|| item.tool_intents.last())
                    .map(|intent| {
                        let intent_text = intent.intent.trim();
                        if intent_text.is_empty() {
                            intent.tool_name.clone()
                        } else {
                            intent_text.to_string()
                        }
                    })
                    .or_else(|| Some(item.content.clone()))
            });
        let activity = if !is_live_status(&member.status) {
            member
                .detail
                .clone()
                .filter(|detail| !detail.trim().is_empty())
                .or_else(|| {
                    member
                        .runtime
                        .live_status
                        .as_ref()
                        .and_then(|live| live.stop_reason.clone())
                })
        } else {
            task_activity.or_else(|| member.detail.clone())
        }
        .map(|text| text.lines().next().unwrap_or_default().trim().to_string())
        .filter(|text| !text.is_empty());
        Self {
            session_id: member.session_id.clone(),
            gateway_icon: None,
            live_status: member.runtime.live_status.clone(),
            shortcut: None,
            name: member.friendly_name.clone(),
            status: if member.runtime.wait_reason.is_some() && is_live_status(&member.status) {
                "waiting".to_string()
            } else {
                member.status.clone()
            },
            wait_reason: member.runtime.wait_reason.clone(),
            wait_age_secs: member.runtime.wait_age_secs,
            activity,
            age_secs: member.status_age_secs,
            activity_age_secs: member.runtime.activity_age_secs,
            todo_statuses: if member.runtime.todo_statuses.is_empty() {
                member
                    .todo_items
                    .iter()
                    .filter(|item| !crate::todo::todo_status_is_cancelled(&item.status))
                    .map(|item| item.status.clone())
                    .collect()
            } else {
                member
                    .runtime
                    .todo_statuses
                    .iter()
                    .filter(|status| !crate::todo::todo_status_is_cancelled(status))
                    .cloned()
                    .collect()
            },
        }
    }

    pub(super) fn matches(&self, key: &str) -> bool {
        let key = key.trim();
        !key.is_empty()
            && (self.session_id == key
                || self.name.as_deref() == Some(key)
                || crate::id::extract_session_name(&self.session_id) == Some(key))
    }

    pub(super) fn icon(&self) -> String {
        if let Some(icon) = self.gateway_icon {
            return icon.to_string();
        }
        let name = self
            .name
            .as_deref()
            .or_else(|| crate::id::extract_session_name(&self.session_id));
        match name.map(crate::id::session_icon) {
            Some(icon) if icon != "💫" => icon.to_string(),
            _ => name
                .and_then(|name| name.chars().next())
                .map(|c| c.to_string())
                .unwrap_or_else(|| "◆".to_string()),
        }
    }
}

/// Gateway UUIDs have no animal name. Allocate in plan order (before activity
/// sorting), so a worker keeps its icon when live member data disappears.
pub(in crate::tui::ui::messages) fn assign_gateway_icons(
    todos: &[crate::todo::TodoItem],
    agents: &mut Vec<TodoCardAgent>,
) {
    const ICONS: &str = "🦊🐼🦉🐙🐢🦋🐬🐝🐧🐸🦁🐳🐞🐰🐯🐨🦄🦀🐌🐶🐱🐘🦒🐮🐥🐟🐲🐍🦇🐺🐴🦔";
    let mut icons = ICONS.chars().cycle();
    let mut seen = std::collections::HashSet::new();
    for id in todos.iter().filter_map(|todo| todo.assigned_to.as_deref()) {
        if !id.starts_with("gateway-swarm:::") || !seen.insert(id) {
            continue;
        }
        let icon = icons.next();
        if let Some(agent) = agents.iter_mut().find(|agent| agent.session_id == id) {
            if !agent
                .name
                .as_deref()
                .is_some_and(|name| crate::id::session_icon(name) != "💫")
            {
                agent.gateway_icon = icon;
            }
        } else {
            // A display-only owner, not evidence of running work.
            agents.push(TodoCardAgent {
                session_id: id.into(),
                gateway_icon: icon,
                ..Default::default()
            });
        }
    }
}

/// Emoji for an `assigned_to` value with no live member record.
pub(super) fn fallback_icon(assigned_to: &str) -> String {
    let name = crate::id::extract_session_name(assigned_to).unwrap_or(assigned_to);
    let icon = crate::id::session_icon(name);
    if icon == "💫" {
        name.chars()
            .next()
            .map(|c| c.to_string())
            .unwrap_or_default()
    } else {
        icon.to_string()
    }
}

/// Header roster of swarm agents, split into who is still on the job and who
/// has finished: `🦊🐑  · ✓ 🦀🐢`. Working agents (running, queued, blocked,
/// failed) come first with their state marks; agents whose work is done are
/// grouped after a dim `· ✓`. An agent counts as done when every todo it owns
/// is finished, or its status is terminal-success.
pub(crate) fn agent_roster_spans(
    todos: &[&crate::todo::TodoItem],
    agents: &[TodoCardAgent],
) -> Vec<Span<'static>> {
    if crate::todo::stages::has_stages(todos.iter().copied()) {
        // The lane headings already identify all owners.
        return Vec::new();
    }
    let mut order: Vec<(String, String)> = Vec::new();
    for todo in todos {
        let Some(assigned) = todo.assigned_to.as_deref() else {
            continue;
        };
        if assigned == "@self" {
            continue;
        }
        // Lane headings carry ownership. Plain lists retain only owners not
        // already represented by an active task row.
        if todos.iter().any(|item| {
            (item.status == "in_progress"
                || item
                    .group
                    .as_deref()
                    .is_some_and(|group| !group.trim().is_empty()))
                && item.assigned_to.as_deref().is_some_and(|owner| {
                    owner == assigned
                        || agents
                            .iter()
                            .any(|agent| agent.matches(assigned) && agent.matches(owner))
                })
        }) {
            continue;
        }
        let agent = agents.iter().find(|agent| agent.matches(assigned));
        let key = agent
            .map(|agent| agent.session_id.clone())
            .unwrap_or_else(|| assigned.to_string());
        if !order.iter().any(|(existing, _)| *existing == key) {
            order.push((key, assigned.to_string()));
        }
    }
    let mut working = Vec::new();
    let mut done = Vec::new();
    for (_, assigned) in &order {
        let agent = agents.iter().find(|agent| agent.matches(assigned));
        let icon = agent
            .map(TodoCardAgent::icon)
            .unwrap_or_else(|| fallback_icon(assigned));
        let owns_open_work = todos.iter().any(|todo| {
            !is_done(todo)
                && todo.assigned_to.as_deref().is_some_and(|owner| {
                    owner == assigned || agent.is_some_and(|agent| agent.matches(owner))
                })
        });
        let status = agent.map(|agent| agent.status.as_str()).unwrap_or("");
        let finished = (!assigned.starts_with("gateway-swarm:::")
            && matches!(status, "completed" | "done" | "stopped"))
            || (!owns_open_work && !matches!(status, "failed" | "crashed"));
        if finished {
            done.push(Span::raw(icon));
        } else {
            working.push(Span::raw(icon));
            if let Some((mark, color)) = agent_state_mark(status) {
                working.push(Span::styled(mark, Style::default().fg(color)));
            }
        }
    }
    let mut spans = Vec::new();
    if working.is_empty() && done.is_empty() {
        return spans;
    }
    spans.push(Span::raw("  "));
    spans.extend(working.iter().cloned());
    if !done.is_empty() {
        let dim = Style::default().fg(later_phase_color());
        spans.push(Span::styled(
            if working.is_empty() {
                "✓ "
            } else {
                "  · ✓ "
            },
            dim,
        ));
        spans.extend(done);
    }
    spans
}

pub(super) fn agent_state_mark(status: &str) -> Option<(&'static str, Color)> {
    match status {
        "waiting" => Some(("◷", rgb(225, 165, 90))),
        "failed" | "crashed" => Some(("✗", todo_failure_color())),
        "blocked" | "waiting_network" | "running_stale" => Some(("⏸", rgb(225, 165, 90))),
        "stopped" => Some(("◼", todo_meta_color())),
        _ => None,
    }
}

/// Worker states that mean the agent is actively running right now.
pub(super) fn is_live_status(status: &str) -> bool {
    jcode_tui_render::swarm_gallery::is_active_status(status)
}

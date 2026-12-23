// Purpose: Project task progress, output tails, todo items, tool intents and batch status into swarm and UI updates.
// Invariants: Bound visible details while preserving full runtime status and correlate batch progress by tool identity.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/background_progress.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/swarm.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/background_progress.rs
// ├── crates/jcode-app-core/src/server/background_task_event_tests.rs
// └── crates/jcode-app-core/src/server/background_tasks.rs
use super::*;

pub(in crate::server) async fn dispatch_background_task_progress(
    task: &crate::bus::BackgroundTaskProgressEvent,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
) {
    let notification = format_background_task_progress_markdown(task);
    if fanout_session_event(
        swarm_members,
        &task.session_id,
        ServerEvent::Notification {
            from_session: "background_task".to_string(),
            from_name: Some("background task".to_string()),
            notification_type: NotificationType::Message {
                scope: Some("background_task".to_string()),
                channel: None,
                tldr: None,
            },
            message: notification,
        },
    )
    .await
        == 0
    {
        crate::logging::warn(&format!(
            "Failed to notify attached clients for background task progress on session {}",
            task.session_id
        ));
    }
}

/// Update a swarm worker's cached output tail and rebroadcast swarm status so
/// the coordinator's inline gallery can render the live viewport. The tail is
/// already capped by the producer; we only store and fan it out.
pub(in crate::server) async fn dispatch_swarm_output_tail(
    tail: &crate::bus::SwarmOutputTail,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
    swarms_by_id: &Arc<RwLock<HashMap<String, HashSet<String>>>>,
) {
    let swarm_id = {
        let mut members = swarm_members.write().await;
        let Some(member) = members.get_mut(&tail.session_id) else {
            return;
        };
        member.output_tail = Some(tail.tail.clone());
        member.swarm_id.clone()
    };
    if let Some(swarm_id) = swarm_id {
        crate::server::swarm::broadcast_swarm_status(&swarm_id, swarm_members, swarms_by_id).await;
    }
}

/// Update a swarm member's aggregate todo progress (completed/total) and a
/// compact snapshot of the items themselves from a `TodoUpdated` bus event,
/// then rebroadcast swarm status so coordinators see the counter move and the
/// focused inline panel can list what the agent is working through. Only the
/// counts and capped display essentials cross the swarm boundary.
pub(in crate::server) async fn dispatch_swarm_todo_progress(
    event: &crate::bus::TodoEvent,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
    swarms_by_id: &Arc<RwLock<HashMap<String, HashSet<String>>>>,
) {
    let total = event.todos.len() as u32;
    let completed = event
        .todos
        .iter()
        .filter(|t| t.status == "completed")
        .count() as u32;
    let progress = if total == 0 {
        None
    } else {
        Some((completed, total))
    };
    let mut items = compact_todo_items(&event.todos);
    let (statuses, blocked_reason) = todo_runtime_projection(&event.todos);

    let swarm_id = {
        let mut members = swarm_members.write().await;
        let Some(member) = members.get_mut(&event.session_id) else {
            return;
        };
        // Keep tool activity attached while the same todo remains active. A
        // transition to a different active item starts a fresh intent history.
        let old_active = member
            .todo_items
            .iter()
            .find(|item| item.status == "in_progress");
        let new_active = items.iter_mut().find(|item| item.status == "in_progress");
        if let (Some(old), Some(new)) = (old_active, new_active)
            && old.content == new.content
        {
            new.tool_intents = old.tool_intents.clone();
        }
        if member.todo_progress == progress
            && member.todo_items == items
            && member.runtime.todo_statuses == statuses
            && member.runtime.todo_blocked_reason == blocked_reason
        {
            return; // no change, skip the broadcast
        }
        member.todo_progress = progress;
        member.todo_items = items;
        member.runtime.todo_statuses = statuses;
        member.runtime.todo_blocked_reason = blocked_reason;
        member.swarm_id.clone()
    };
    if let Some(swarm_id) = swarm_id {
        crate::server::swarm::broadcast_swarm_status(&swarm_id, swarm_members, swarms_by_id).await;
    }
}

/// Mirror a worker's three most recent agent-provided tool intents beneath its
/// active todo. Running/completed/error events update the same correlated row.
pub(in crate::server) async fn dispatch_swarm_tool_activity(
    event: &crate::bus::ToolEvent,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
    swarms_by_id: &Arc<RwLock<HashMap<String, HashSet<String>>>>,
) {
    let swarm_id = {
        let mut members = swarm_members.write().await;
        let Some(member) = members.get_mut(&event.session_id) else {
            return;
        };
        if !update_active_todo_tool(&mut member.todo_items, event) {
            return;
        }
        member.swarm_id.clone()
    };

    if let Some(swarm_id) = swarm_id {
        crate::server::swarm::broadcast_swarm_status(&swarm_id, swarm_members, swarms_by_id).await;
    }
}

pub(in crate::server) async fn dispatch_swarm_runtime_status(
    event: &crate::bus::SubagentStatus,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
    swarms_by_id: &Arc<RwLock<HashMap<String, HashSet<String>>>>,
) {
    let Some(model) = event
        .model
        .as_ref()
        .filter(|model| !model.trim().is_empty())
    else {
        return;
    };
    let swarm_id = {
        let mut members = swarm_members.write().await;
        let Some(member) = members.get_mut(&event.session_id) else {
            return;
        };
        if member.runtime.model.as_ref() == Some(model) {
            return;
        }
        member.runtime.model = Some(model.clone());
        member.swarm_id.clone()
    };
    if let Some(swarm_id) = swarm_id {
        crate::server::swarm::broadcast_swarm_status(&swarm_id, swarm_members, swarms_by_id).await;
    }
}

pub(in crate::server) async fn dispatch_swarm_batch_progress(
    progress: &crate::bus::BatchProgress,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
    swarms_by_id: &Arc<RwLock<HashMap<String, HashSet<String>>>>,
) {
    if progress.total == 0 {
        return;
    }
    let swarm_id = {
        let mut members = swarm_members.write().await;
        let Some(member) = members.get_mut(&progress.session_id) else {
            return;
        };
        if !update_active_todo_batch_progress(&mut member.todo_items, progress) {
            return;
        }
        member.swarm_id.clone()
    };
    if let Some(swarm_id) = swarm_id {
        crate::server::swarm::broadcast_swarm_status(&swarm_id, swarm_members, swarms_by_id).await;
    }
}

pub(super) fn update_active_todo_batch_progress(
    todo_items: &mut [crate::protocol::SwarmTodoItem],
    progress: &crate::bus::BatchProgress,
) -> bool {
    let Some(tool) = todo_items
        .iter_mut()
        .find(|todo| todo.status == "in_progress")
        .and_then(|todo| {
            todo.tool_intents
                .iter_mut()
                .find(|tool| tool.tool_call_id == progress.tool_call_id)
        })
    else {
        return false;
    };
    let next = crate::protocol::SwarmToolProgress {
        current: progress.completed as u64,
        total: progress.total as u64,
        unit: Some("tools".to_string()),
    };
    if tool.progress.as_ref() == Some(&next) {
        return false;
    }
    tool.progress = Some(next);
    true
}

pub(super) fn update_active_todo_tool(
    todo_items: &mut [crate::protocol::SwarmTodoItem],
    event: &crate::bus::ToolEvent,
) -> bool {
    let Some(intent) = event
        .intent
        .as_deref()
        .map(str::trim)
        .filter(|intent| !intent.is_empty())
    else {
        return false;
    };
    let Some(active) = todo_items
        .iter_mut()
        .find(|item| item.status == "in_progress")
    else {
        return false;
    };

    let status = event.status.as_str().to_string();
    if let Some(existing) = active
        .tool_intents
        .iter_mut()
        .find(|tool| tool.tool_call_id == event.tool_call_id)
    {
        existing.tool_name = event.tool_name.clone();
        existing.intent = cap_chars(intent, SWARM_TOOL_INTENT_CAP);
        existing.status = status;
    } else {
        active.tool_intents.push(crate::protocol::SwarmToolIntent {
            tool_call_id: event.tool_call_id.clone(),
            tool_name: event.tool_name.clone(),
            intent: cap_chars(intent, SWARM_TOOL_INTENT_CAP),
            status,
            progress: None,
        });
        if active.tool_intents.len() > SWARM_TOOL_INTENTS_CAP {
            active
                .tool_intents
                .drain(..active.tool_intents.len() - SWARM_TOOL_INTENTS_CAP);
        }
    }
    true
}

/// Max todo entries mirrored across the swarm status boundary per member.
pub(super) const SWARM_TODO_ITEMS_CAP: usize = 12;
/// Max characters per mirrored todo entry.
const SWARM_TODO_CONTENT_CAP: usize = 120;
const SWARM_TOOL_INTENTS_CAP: usize = 3;
const SWARM_TOOL_INTENT_CAP: usize = 120;

fn todo_display_status(todo: &crate::todo::TodoItem) -> String {
    if crate::todo::todo_requires_user_auth(todo) {
        "requires_user_auth".into()
    } else {
        todo.status.clone()
    }
}

/// The worker as a whole is paused for the user only when every unfinished
/// item needs authorization. Independent pending/running work stays actionable.
pub(in crate::server) fn todo_runtime_projection(
    todos: &[crate::todo::TodoItem],
) -> (Vec<String>, Option<String>) {
    let statuses = todos.iter().map(todo_display_status).collect();
    let unfinished: Vec<_> = todos
        .iter()
        .filter(|todo| crate::todo::is_incomplete_todo(todo))
        .collect();
    let reason = (!unfinished.is_empty()
        && unfinished
            .iter()
            .all(|todo| crate::todo::todo_requires_user_auth(todo)))
    .then(|| {
        unfinished
            .iter()
            .filter_map(|todo| todo.requires_user_auth.as_ref())
            .map(|required| required.reason.trim().to_string())
            .collect::<Vec<_>>()
            .join("; ")
    })
    .map(|reason| format!("Needs your login: {reason}"));
    (statuses, reason)
}

/// Build the capped, display-only todo snapshot that crosses the swarm
/// boundary. Prefers showing the active window: everything from the first
/// non-completed item onward, then backfills with the most recent completed
/// items if there is room left in the cap.
pub(in crate::server) fn compact_todo_items(
    todos: &[crate::todo::TodoItem],
) -> Vec<crate::protocol::SwarmTodoItem> {
    let first_open = todos
        .iter()
        .position(|t| t.status != "completed")
        .unwrap_or_else(|| todos.len().saturating_sub(SWARM_TODO_ITEMS_CAP));
    // Show a little completed context above the active window when possible.
    let start = first_open.saturating_sub(2);
    todos
        .iter()
        .skip(start)
        .take(SWARM_TODO_ITEMS_CAP)
        .map(|t| crate::protocol::SwarmTodoItem {
            content: cap_chars(&t.content, SWARM_TODO_CONTENT_CAP),
            status: todo_display_status(t),
            tool_intents: Vec::new(),
        })
        .collect()
}

fn cap_chars(s: &str, cap: usize) -> String {
    if s.chars().count() <= cap {
        return s.to_string();
    }
    let mut out: String = s.chars().take(cap.saturating_sub(1)).collect();
    out.push('…');
    out
}

pub(in crate::server) async fn dispatch_ui_activity(
    activity: &crate::bus::UiActivity,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
) {
    if activity.message.trim().is_empty() {
        return;
    }
    let Some(session_id) = activity.session_id.as_deref() else {
        return;
    };

    if fanout_session_event(
        swarm_members,
        session_id,
        ServerEvent::Notification {
            from_session: "jcode".to_string(),
            from_name: Some("Jcode".to_string()),
            notification_type: NotificationType::Message {
                scope: Some(activity.kind.scope().to_string()),
                channel: None,
                tldr: None,
            },
            message: activity.message.clone(),
        },
    )
    .await
        == 0
    {
        crate::logging::warn(&format!(
            "Failed to notify attached clients for UI activity on session {}",
            session_id
        ));
    }
}

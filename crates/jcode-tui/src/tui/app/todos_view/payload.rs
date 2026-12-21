// Purpose: Load session todos, goals and plans from disk and build the todo card JSON payload and change-detection hashes for todos, agents and background tasks.
// Invariants: Cancelled todos are hidden from live lists without rewriting snapshots, and encoding failures keep the previous payload or a nonzero fingerprint.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/todos_view/payload.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-task-types/src/todo.rs
// ├── crates/jcode-tui/src/tui/ui_messages.rs
// ├── crates/jcode-tui/src/tui/ui_todo_stages.rs
// ├── external: serde_json [runtime]
// └── external: std [runtime]
use super::*;

/// Pinned-todo-band payload for any session, read from disk. Used by the
/// `/resume` preview so it shows the same band as the live chat. `None` when the
/// session has no todos.
pub(crate) fn pinned_todos_payload_for_session(session_id: &str) -> Option<String> {
    let todos = load_current_session_todos(Some(session_id));
    if todos.is_empty() {
        return None;
    }
    let goals = load_current_session_goals(Some(session_id));
    let plan = load_current_session_plan(Some(session_id));
    Some(todo_card_payload_json(&todos, &plan, &goals))
}

pub(super) fn load_current_session_todos(session_id: Option<&str>) -> Vec<TodoItem> {
    let Some(session_id) = session_id else {
        return Vec::new();
    };
    visible_todos(crate::todo::load_todos(session_id).unwrap_or_else(|error| {
        crate::logging::debug(&format!("Could not load current todos: {error}"));
        Vec::new()
    }))
}

// Project live lists without rewriting old snapshots or replay events.
pub(super) fn visible_todos(mut items: Vec<TodoItem>) -> Vec<TodoItem> {
    items.retain(|item| !crate::todo::todo_status_is_cancelled(&item.status));
    items
}

pub(super) fn load_current_session_goals(session_id: Option<&str>) -> Vec<crate::todo::TodoGoal> {
    let Some(session_id) = session_id else {
        return Vec::new();
    };
    crate::todo::load_goals(session_id).unwrap_or_else(|_| Default::default())
}

pub(super) fn load_current_session_plan(session_id: Option<&str>) -> crate::todo::TodoPlan {
    let Some(session_id) = session_id else {
        return crate::todo::TodoPlan::default();
    };
    crate::todo::load_plan(session_id).unwrap_or_else(|_| Default::default())
}

pub(super) fn todo_card_payload_json(
    todos: &[TodoItem],
    plan: &crate::todo::TodoPlan,
    goals: &[crate::todo::TodoGoal],
) -> String {
    todo_card_payload_json_with_agents(todos, plan, goals, &[])
}

pub(super) fn with_background_tasks(
    content: String,
    tasks: &[crate::tui::ui::TodoCardBackgroundTask],
) -> String {
    let Ok(mut payload) = serde_json::from_str::<serde_json::Value>(&content) else {
        return content;
    };
    match serde_json::to_value(tasks) {
        Ok(tasks) => payload["background_tasks"] = tasks,
        Err(error) => {
            crate::logging::warn(&format!("Cannot encode todo background tasks: {error}"));
            return content;
        }
    }
    payload.to_string()
}

pub(super) fn hash_background_tasks(tasks: &[crate::tui::ui::TodoCardBackgroundTask]) -> u64 {
    if tasks.is_empty() {
        return 0;
    }
    let mut hasher = DefaultHasher::new();
    match serde_json::to_string(tasks) {
        Ok(serialized) => serialized.hash(&mut hasher),
        Err(error) => {
            crate::logging::warn(&format!(
                "Cannot fingerprint todo background tasks: {error}"
            ));
            // Avoid mistaking a failed encoding for an empty task list.
            tasks.len().hash(&mut hasher);
        }
    }
    hasher.finish()
}

pub(super) fn todo_card_payload_json_with_agents(
    todos: &[TodoItem],
    plan: &crate::todo::TodoPlan,
    goals: &[crate::todo::TodoGoal],
    agents: &[crate::tui::ui::TodoCardAgent],
) -> String {
    let mut payload = serde_json::json!({
        "todos": todos,
        "plan": plan,
        "goals": goals,
    });
    if !agents.is_empty() {
        match serde_json::to_value(agents) {
            Ok(agents) => payload["agents"] = agents,
            Err(error) => {
                crate::logging::warn(&format!("Cannot encode todo agents: {error}"));
            }
        }
    }
    serde_json::to_string(&payload).unwrap_or_else(|_| r#"{"todos":[],"goals":[]}"#.to_string())
}

pub(super) fn advance_todo_agent_elapsed(
    agent: &mut crate::tui::ui::TodoCardAgent,
    elapsed: std::time::Duration,
) {
    if let Some(live) = &mut agent.live_status {
        live.elapsed_ms = live
            .elapsed_ms
            .saturating_add(elapsed.as_millis().min(u64::MAX as u128) as u64);
    }
    for age in [
        &mut agent.age_secs,
        &mut agent.activity_age_secs,
        &mut agent.wait_age_secs,
    ]
    .into_iter()
    .flatten()
    {
        *age = age.saturating_add(elapsed.as_secs());
    }
}

pub(super) fn hash_todo_card_agents(agents: &[crate::tui::ui::TodoCardAgent]) -> u64 {
    let mut hasher = DefaultHasher::new();
    for agent in agents {
        agent.session_id.hash(&mut hasher);
        agent.shortcut.hash(&mut hasher);
        agent.status.hash(&mut hasher);
        agent.activity.hash(&mut hasher);
        agent.todo_statuses.hash(&mut hasher);
        agent.wait_reason.hash(&mut hasher);
        // The wire snapshot is small and includes every visible status field.
        serde_json::to_string(&agent.live_status)
            .unwrap_or_else(|_| Default::default())
            .hash(&mut hasher);
        // Hash every displayed age, including quiet activity and scoped waits.
        for age in [agent.age_secs, agent.activity_age_secs, agent.wait_age_secs] {
            age.map(|age| if age < 60 { age } else { age / 60 * 60 })
                .hash(&mut hasher);
        }
    }
    hasher.finish()
}

pub(super) fn hash_todos_payload(
    session_id: Option<&str>,
    todos: &[TodoItem],
    plan: &crate::todo::TodoPlan,
    goals: &[crate::todo::TodoGoal],
) -> u64 {
    let mut hasher = DefaultHasher::new();
    session_id.hash(&mut hasher);
    for todo in todos {
        todo.id.hash(&mut hasher);
        todo.content.hash(&mut hasher);
        todo.status.hash(&mut hasher);
        todo.priority.hash(&mut hasher);
        todo.group.hash(&mut hasher);
        todo.lane_after.hash(&mut hasher);
        todo.confidence.hash(&mut hasher);
        todo.completion_confidence.hash(&mut hasher);
        todo.blocked_by.hash(&mut hasher);
        todo.requires_user_auth
            .as_ref()
            .map(|auth| &auth.reason)
            .hash(&mut hasher);
        todo.waiting_on.hash(&mut hasher);
        todo.waiting_reason.hash(&mut hasher);
        todo.assigned_to.hash(&mut hasher);
        todo.stage.hash(&mut hasher);
    }
    plan.user_intention.hash(&mut hasher);
    plan.understands_user_intent.hash(&mut hasher);
    plan.future_work.hash(&mut hasher);
    for goal in goals {
        goal.group.hash(&mut hasher);
        goal.closed_feedback_loop.hash(&mut hasher);
        goal.feedback_loop.hash(&mut hasher);
        goal.feedback_loop_relevance.hash(&mut hasher);
        goal.feedback_loop_coverage.hash(&mut hasher);
        goal.feedback_loop_traceability.hash(&mut hasher);
        goal.delivery_state.hash(&mut hasher);
        goal.verification_state.hash(&mut hasher);
        goal.difficulty.hash(&mut hasher);
        goal.autonomy.hash(&mut hasher);
        goal.cannot_complete.hash(&mut hasher);
    }
    hasher.finish()
}

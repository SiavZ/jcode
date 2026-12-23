// Purpose: Compose todo editing, validate session-owned waits and produce public todo cards and write-mode counts.
// Invariants: Validate all requested dependencies before arming delivery and keep storage IDs out of the model-facing todo projection.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/todo.rs
// ├── crates/jcode-app-core/src/server/await_members_state.rs
// ├── crates/jcode-app-core/src/tool/todo/assessment.rs
// ├── crates/jcode-app-core/src/tool/todo/execution.rs
// ├── crates/jcode-app-core/src/tool/todo/input.rs
// ├── crates/jcode-app-core/src/tool/todo/patch.rs
// ├── crates/jcode-app-core/src/tool/todo/schema.rs
// ├── crates/jcode-app-core/src/tool/todo_future.rs
// ├── crates/jcode-app-core/src/tool/todo_goals.rs
// ├── crates/jcode-app-core/src/tool/todo_lane_dependency_tests.rs
// ├── crates/jcode-app-core/src/tool/todo_name_tests.rs
// ├── crates/jcode-app-core/src/tool/todo_names.rs
// ├── crates/jcode-app-core/src/tool/todo_normalize.rs
// ├── crates/jcode-app-core/src/tool/todo_pause_tests.rs
// ├── crates/jcode-app-core/src/tool/todo_telemetry.rs
// ├── crates/jcode-app-core/src/tool/todo_tests.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-todo-policy/src/await_dependency.rs
// ├── crates/jcode-todo-policy/src/quality.rs
// ├── crates/jcode-tool-core/src/lib.rs
// ├── crates/jcode-tool-types/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: async_trait [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/tool/todo.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/tool/registry_builtins.rs
// ├── crates/jcode-app-core/src/tool/todo/assessment.rs
// ├── crates/jcode-app-core/src/tool/todo/execution.rs
// ├── crates/jcode-app-core/src/tool/todo/input.rs
// ├── crates/jcode-app-core/src/tool/todo/patch.rs
// ├── crates/jcode-app-core/src/tool/todo_execution_tests.rs
// ├── crates/jcode-app-core/src/tool/todo_goals.rs
// ├── crates/jcode-app-core/src/tool/todo_lane_dependency_tests.rs
// ├── crates/jcode-app-core/src/tool/todo_name_tests.rs
// ├── crates/jcode-app-core/src/tool/todo_pause_tests.rs
// ├── crates/jcode-app-core/src/tool/todo_telemetry.rs
// ├── crates/jcode-app-core/src/tool/todo_tests.rs
// ├── crates/jcode-app-core/src/tool/todo_tests/completion.rs
// ├── crates/jcode-app-core/src/tool/todo_tests/hierarchy.rs
// └── crates/jcode-app-core/src/tool/todo_tests/plan_writes.rs
#![cfg_attr(test, allow(clippy::await_holding_lock))]
use super::{Tool, ToolContext, ToolOutput};
use crate::bus::{Bus, BusEvent, TodoEvent};
#[cfg(test)]
use crate::todo::save_todos;
use crate::todo::{
    GateObservation, GateObservationKind, SEVERE_INTENT_MISUNDERSTANDING,
    TODO_INTENT_UNDERSTANDING_CONTINUATION_MESSAGE, TodoGoal, TodoGoalChange, TodoGoalField,
    TodoItem, TodoPlan, TodoPlanChange, TodoPlanField, append_gate_observations,
    feedback_loop_passes, intent_understanding_passes, load_goals, load_plan, load_todos,
    save_goals, save_plan, update_todo_review_cycle,
};
use anyhow::{Result, bail};
use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;

pub struct TodoTool;

#[path = "todo_names.rs"]
mod names;

#[path = "todo_future.rs"]
mod future;

#[cfg(test)]
#[path = "todo_name_tests.rs"]
mod name_tests;

#[cfg(test)]
#[path = "todo_pause_tests.rs"]
mod pause_tests;

#[cfg(test)]
#[path = "todo_lane_dependency_tests.rs"]
mod lane_dependency_tests;

mod input;
use input::*;
mod patch;
use patch::*;
mod assessment;
use assessment::*;
mod schema;

/// Validate the entire replacement before touching either todo storage or
/// background delivery. A terminal dependency remains valid but needs no wake.
async fn prepare_background_dependencies(
    manager: &crate::background::BackgroundTaskManager,
    session_id: &str,
    previous: &[TodoItem],
    todos: &[TodoItem],
) -> Result<()> {
    let mut ids: HashMap<&str, (bool, bool)> = HashMap::new();
    for todo in todos {
        let prior = previous.iter().find(|old| old.id == todo.id);
        let active = !crate::todo::todo_status_is_completed(&todo.status)
            && !crate::todo::todo_status_is_cancelled(&todo.status)
            && !crate::todo::todo_requires_user_auth(todo);
        for id in &todo.waiting_on {
            // Check before the manager constructs any filesystem path.
            if id.is_empty()
                || !id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
            {
                bail!("Invalid waiting_on background task ID: {id}");
            }
            let is_new = !prior.is_some_and(|old| old.waiting_on.contains(id));
            let entry = ids.entry(id).or_default();
            entry.0 |= is_new;
            entry.1 |= active;
        }
    }
    let mut running = Vec::new();
    let mut awaits = Vec::new();
    for (id, (is_new, active)) in ids {
        if id.starts_with(crate::todo::await_dependency::ID_PREFIX) {
            let dependency =
                crate::todo::await_dependency::load(&crate::storage::runtime_dir(), id);
            match dependency {
                Some(dependency) => {
                    if dependency.session_id != session_id {
                        bail!("waiting_on await does not belong to this session: {id}");
                    }
                    if active && dependency.is_running() {
                        awaits.push(id);
                    }
                }
                None if is_new => bail!("Unknown waiting_on await dependency: {id}"),
                None => {}
            }
            continue;
        }
        let Some(task) = manager.dependency_status(session_id, id).await else {
            if is_new {
                bail!("Unknown waiting_on background task: {id}");
            }
            // Cleanup can remove historical task files. Retaining that same
            // todo's reference must not prevent unrelated or assessment writes.
            continue;
        };
        if task.task_id != id {
            bail!("Unknown waiting_on background task: {id}");
        }
        if task.session_id != session_id {
            bail!("waiting_on background task does not belong to this session: {id}");
        }
        if active && task.status == crate::bus::BackgroundTaskStatus::Running {
            running.push(id);
        }
    }
    for id in awaits {
        crate::server::subscribe_await_dependency(id, session_id)?;
    }
    for id in running {
        // The task may finish between validation and subscription. Terminal
        // dependencies do not block, and callers re-read current task state.
        manager.update_delivery(id, true, true).await?;
    }
    Ok(())
}

impl TodoTool {
    pub fn new() -> Self {
        Self
    }
}

/// How a todo call wrote, for measuring whether agents use incremental edits
/// instead of resending the list. Counted locally in
/// `~/.jcode/stats/todo-write-modes.json`; nothing leaves the machine.
fn todo_write_mode(input: &Value) -> &'static str {
    let has = |key: &str| input.get(key).is_some_and(|value| !value.is_null());
    match (
        has("todos") || has("phases"),
        has("update") || has("add") || has("remove") || has("cancel"),
    ) {
        (true, _) => "full",
        (false, true) => "patch",
        (false, false) if has("goals") || has("plan") || has("future_work") => "assessment",
        _ => "read",
    }
}

fn record_todo_write_mode(input: &Value) {
    static COUNTER_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let Ok(_guard) = COUNTER_LOCK.lock() else {
        return;
    };
    let mode = todo_write_mode(input);
    let Ok(dir) = crate::storage::jcode_dir().map(|dir| dir.join("stats")) else {
        return;
    };
    let path = dir.join("todo-write-modes.json");
    let mut counts: HashMap<String, u64> = std::fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    *counts.entry(mode.to_string()).or_default() += 1;
    if let Err(error) = std::fs::create_dir_all(&dir) {
        crate::logging::warn(&format!(
            "Failed to create todo statistics directory {}: {error}",
            dir.display()
        ));
        return;
    }
    if let Err(error) = crate::storage::write_json_fast(&path, &counts) {
        crate::logging::warn(&format!(
            "Failed to persist todo write statistics {}: {error}",
            path.display()
        ));
    }
}

/// Normalize a goal's group label: trimmed, with empty/whitespace collapsed
/// to `None` (the implicit goal of an ungrouped list).
#[path = "todo_telemetry.rs"]
mod todo_telemetry;
use todo_telemetry::*;

#[path = "todo_goals.rs"]
mod todo_goals;
use todo_goals::{
    clear_resumed_goal_cannot_complete, ignored_goal_groups_note, merge_goals, prune_orphaned_goals,
};

fn build_todo_output(
    todos: Vec<TodoItem>,
    plan: TodoPlan,
    goals: Vec<TodoGoal>,
    plan_change: Option<TodoPlanChange>,
    goal_changes: Option<Vec<TodoGoalChange>>,
    continuations: impl IntoIterator<Item = String>,
) -> Result<ToolOutput> {
    let remaining = todos
        .iter()
        .filter(|todo| todo.status != "completed")
        .count();
    let mut text = serde_json::to_string_pretty(&names::public_todos(&todos)?)?;
    if plan != TodoPlan::default() {
        text.push_str("\n\nPlan:\n");
        text.push_str(&serde_json::to_string_pretty(&plan)?);
    }
    if !goals.is_empty() {
        text.push_str("\n\nGoals:\n");
        text.push_str(&serde_json::to_string_pretty(&goals)?);
    }
    if let Some(plan_change) = plan_change.as_ref() {
        text.push_str("\n\nPlan updates:\n");
        text.push_str(&serde_json::to_string_pretty(plan_change)?);
    }
    if let Some(goal_changes) = goal_changes.as_ref().filter(|changes| !changes.is_empty()) {
        text.push_str("\n\nGoal updates:\n");
        text.push_str(&serde_json::to_string_pretty(goal_changes)?);
    }
    for continuation in continuations {
        text.push_str("\n\n");
        text.push_str(&continuation);
    }
    let mut metadata = json!({"todos": todos, "plan": plan, "goals": goals});
    if let Some(plan_change) = plan_change {
        metadata["plan_update"] = serde_json::to_value(plan_change)?;
    }
    if let Some(goal_changes) = goal_changes.filter(|changes| !changes.is_empty()) {
        metadata["goal_updates"] = serde_json::to_value(goal_changes)?;
    }
    Ok(ToolOutput::new(text)
        .with_title(format!("{} todos", remaining))
        .with_metadata(metadata))
}

#[path = "todo_normalize.rs"]
mod normalize;
use normalize::normalize_todo_input;

mod execution;

#[cfg(test)]
#[path = "todo_tests.rs"]
mod tests;

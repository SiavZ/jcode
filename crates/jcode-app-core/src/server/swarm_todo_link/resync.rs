// Purpose: Refresh a coordinator’s derived lane plan when its todo list changes.
// Invariants: Leave hand-written plans untouched and retain completed lanes, worker ownership and running status across rebuilds.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/swarm_todo_link/resync.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/swarm_todo_link.rs
// ├── crates/jcode-plan/src/graph.rs
// ├── crates/jcode-plan/src/model.rs
// ├── crates/jcode-task-types/src/todo.rs
// ├── crates/jcode-todo-policy/src/stages/layout.rs
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/swarm_todo_link/resync.rs
// ├── crates/jcode-app-core/src/server/bus_monitor.rs
// ├── crates/jcode-app-core/src/server/swarm_todo_link.rs
// ├── crates/jcode-app-core/src/server/swarm_todo_link/tests.rs
// └── crates/jcode-app-core/src/server/swarm_todo_link/tests/assignments.rs
use super::*;

/// Re-derive a lane plan from the coordinator's todos, keeping the status and
/// owner of lanes already in `existing`. `None` when `existing` is not a lane
/// plan (hand-written plans stay authoritative) or nothing changed.
pub(crate) fn resync_lane_plan(todos: &[TodoItem], existing: &[PlanItem]) -> Option<Vec<PlanItem>> {
    if existing.is_empty() || !existing.iter().all(|item| is_lane_task(&item.id)) {
        return None;
    }
    let mut items = plan_items_from_todos(todos);
    for item in &mut items {
        if let Some(previous) = existing.iter().find(|previous| previous.id == item.id) {
            item.status = previous.status.clone();
            item.assigned_to = previous.assigned_to.clone();
        }
    }
    // Keep finished lanes that dropped out of the open todos, so a completed
    // lane is not forgotten and its dependants stay satisfied.
    for previous in existing {
        if !items.iter().any(|item| item.id == previous.id)
            && crate::plan::is_completed_status(&previous.status)
        {
            items.push(previous.clone());
        }
    }
    (items.as_slice() != existing).then_some(items)
}

/// Keep a running lane plan mirroring the coordinator's todo list on every
/// todo save, so lanes added or reshaped mid-run are picked up without a
/// relaunch. Returns the swarm id when the plan changed.
pub(crate) async fn resync_plan_after_todo_save(
    session_id: &str,
    todos: &[TodoItem],
    swarm_members: &std::sync::Arc<
        tokio::sync::RwLock<std::collections::HashMap<String, super::super::SwarmMember>>,
    >,
    swarm_plans: &std::sync::Arc<
        tokio::sync::RwLock<std::collections::HashMap<String, super::super::VersionedPlan>>,
    >,
    swarm_coordinators: &std::sync::Arc<
        tokio::sync::RwLock<std::collections::HashMap<String, String>>,
    >,
) -> Option<String> {
    let swarm_id = swarm_members
        .read()
        .await
        .get(session_id)
        .and_then(|member| member.swarm_id.clone())?;
    if swarm_coordinators
        .read()
        .await
        .get(&swarm_id)
        .map(String::as_str)
        != Some(session_id)
    {
        return None;
    }
    let mut plans = swarm_plans.write().await;
    // Worker-owned lanes are dispatched without a launch call, so the first
    // save that has one seeds the lane plan that status views read.
    let wants_plan = todos.iter().any(crate::todo::stages::lane_requests_worker);
    if wants_plan
        && plans
            .get(&swarm_id)
            .is_none_or(|plan| plan.items.is_empty())
    {
        let items = plan_items_from_todos(todos);
        if !items.is_empty() {
            let plan = plans
                .entry(swarm_id.clone())
                .or_insert_with(super::super::VersionedPlan::new);
            plan.replace_items(items);
            plan.participants.insert(session_id.to_string());
            plan.version += 1;
            return Some(swarm_id);
        }
    }
    let plan = plans.get_mut(&swarm_id)?;
    let items = resync_lane_plan(todos, &plan.items)?;
    plan.replace_items(items);
    plan.version += 1;
    Some(swarm_id)
}

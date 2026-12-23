// Purpose: Select runnable assignments, apply reclaim limits and derive control instructions and assignment affinities.
// Invariants: Respect terminal status and dependency blockers, reject ambiguous targets and count dead-owner reclaims.
// Outbound module/file tree:
// crates/jcode-plan/src/lib.rs
// ├── crates/jcode-plan/src/graph.rs
// ├── crates/jcode-plan/src/mermaid.rs
// ├── crates/jcode-plan/src/model.rs
// ├── crates/jcode-plan/src/tests.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-plan/src/lib.rs
// ├── crates/jcode-app-core/src/server/assignment_targets.rs
// ├── crates/jcode-app-core/src/server/comm_control.rs
// ├── crates/jcode-app-core/src/server/comm_control/dispatch.rs
// ├── crates/jcode-app-core/src/server/comm_control/handoff.rs
// ├── crates/jcode-app-core/src/server/comm_control/task_control.rs
// ├── crates/jcode-app-core/src/server/comm_control/wake.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/client_attached_dispatch.rs
// ├── crates/jcode-app-core/src/server/debug_swarm_write/proposals.rs
// ├── crates/jcode-app-core/src/server/swarm/progress.rs
// ├── crates/jcode-app-core/src/server/swarm_owner_tests/salvage.rs
// ├── crates/jcode-base/src/plan.rs
// ├── crates/jcode-plan/src/tests.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── crates/jcode-protocol/src/plan_status.rs
// ├── crates/jcode-swarm-core/src/lib.rs
// └── crates/jcode-swarm-core/src/tests.rs
#![deny(unsafe_code)]

mod graph;
pub mod mermaid;
mod model;

pub use graph::*;
pub use model::*;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskControlAction {
    Start,
    Wake,
    Resume,
    Retry,
    Reassign,
    Replace,
    Salvage,
}

impl TaskControlAction {
    pub fn parse(action: &str) -> Option<Self> {
        match action {
            "start" => Some(Self::Start),
            "wake" => Some(Self::Wake),
            "resume" => Some(Self::Resume),
            "retry" => Some(Self::Retry),
            "reassign" => Some(Self::Reassign),
            "replace" => Some(Self::Replace),
            "salvage" => Some(Self::Salvage),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Wake => "wake",
            Self::Resume => "resume",
            Self::Retry => "retry",
            Self::Reassign => "reassign",
            Self::Replace => "replace",
            Self::Salvage => "salvage",
        }
    }
}

pub fn combine_assignment_text(content: &str, message: Option<&str>) -> String {
    if let Some(extra) = message {
        format!(
            "{}\n\nAdditional coordinator instructions:\n{}",
            content, extra
        )
    } else {
        content.to_string()
    }
}

fn restart_instruction_prefix(action: TaskControlAction) -> Option<&'static str> {
    match action {
        TaskControlAction::Resume => Some(
            "Resume your assigned task from the current session context and continue the work.",
        ),
        TaskControlAction::Retry => {
            Some("Retry your assigned task. Fix any earlier issues and continue toward completion.")
        }
        _ => None,
    }
}

pub fn build_control_assignment_text(
    action: TaskControlAction,
    content: &str,
    message: Option<&str>,
) -> String {
    let mut parts = Vec::new();
    if let Some(prefix) = restart_instruction_prefix(action) {
        parts.push(prefix.to_string());
    }
    parts.push(content.to_string());
    if let Some(extra) = message {
        parts.push(format!("Additional coordinator instructions:\n{}", extra));
    }
    parts.join("\n\n")
}

pub fn task_control_action_allows_status(action: TaskControlAction, status: &str) -> bool {
    match action {
        TaskControlAction::Start | TaskControlAction::Wake => status == "queued",
        TaskControlAction::Resume => matches!(status, "queued" | "running" | "running_stale"),
        TaskControlAction::Retry => matches!(status, "failed" | "running_stale"),
        // A completed task must never be reopened by handoff actions.
        TaskControlAction::Reassign | TaskControlAction::Replace | TaskControlAction::Salvage => {
            !is_completed_status(status)
        }
    }
}

pub fn task_control_status_error(action: TaskControlAction, status: &str, task_id: &str) -> String {
    match action {
        TaskControlAction::Start => format!(
            "Task '{}' is '{}' and cannot be started. Use start only for queued assignments.",
            task_id, status
        ),
        TaskControlAction::Wake => format!(
            "Task '{}' is '{}' and cannot be woken. Use wake only for queued assignments.",
            task_id, status
        ),
        TaskControlAction::Resume => format!(
            "Task '{}' is '{}' and cannot be resumed safely.",
            task_id, status
        ),
        TaskControlAction::Retry => format!(
            "Task '{}' is '{}' and cannot be retried. Retry is only for failed or stale work.",
            task_id, status
        ),
        TaskControlAction::Reassign => format!(
            "Task '{}' is already complete. Reassign unfinished work instead.",
            task_id
        ),
        TaskControlAction::Replace => format!(
            "Task '{}' is already complete. Replace is only for unfinished work.",
            task_id
        ),
        TaskControlAction::Salvage => format!(
            "Task '{}' is already complete. Salvage is only for unfinished or failed work.",
            task_id
        ),
    }
}

pub fn assignment_loads(plan: &VersionedPlan) -> HashMap<String, usize> {
    let mut loads = HashMap::new();
    for item in &plan.items {
        if is_terminal_status(&item.status) {
            continue;
        }
        if let Some(assignee) = item.assigned_to.as_ref() {
            *loads.entry(assignee.clone()).or_default() += 1;
        }
    }
    loads
}

pub fn next_unassigned_runnable_item_id(plan: &VersionedPlan) -> Option<String> {
    next_runnable_item_ids(&plan.items, None)
        .into_iter()
        .find(|candidate_id| {
            plan.items
                .iter()
                .find(|item| item.id == *candidate_id)
                .map(|item| item.assigned_to.is_none())
                .unwrap_or(false)
        })
}

/// Cap on automatic reclaims of a node stranded on a dead assignee. Past this,
/// only explicit `retry`/`assign_task` can move the node, so a node whose
/// workers keep dying cannot spawn replacements forever.
pub const MAX_DEAD_ASSIGNEE_RECLAIMS: u32 = 3;

/// The highest-priority runnable (ready) item that is *stranded*: it carries an
/// assignment, but the assignee is dead per `assignee_is_dead` (terminal
/// lifecycle status or no longer a swarm member). Such items are invisible to
/// [`next_unassigned_runnable_item_id`] (which requires `assigned_to == None`),
/// which is how `task_control retry` against a dead worker used to strand a
/// Ready node: retry keeps the assignee, the re-dispatch dies with the session,
/// and automatic assignment skips the node forever. Items at or over
/// [`MAX_DEAD_ASSIGNEE_RECLAIMS`] are excluded.
pub fn next_stranded_runnable_item_id(
    plan: &VersionedPlan,
    assignee_is_dead: &dyn Fn(&str) -> bool,
) -> Option<String> {
    next_runnable_item_ids(&plan.items, None)
        .into_iter()
        .find(|candidate_id| {
            let Some(item) = plan.items.iter().find(|item| item.id == *candidate_id) else {
                return false;
            };
            let Some(assignee) = item.assigned_to.as_deref() else {
                return false;
            };
            if !assignee_is_dead(assignee) {
                return false;
            }
            plan.task_progress
                .get(candidate_id)
                .and_then(|progress| progress.dead_assignee_reclaims)
                .unwrap_or(0)
                < MAX_DEAD_ASSIGNEE_RECLAIMS
        })
}

/// Clear a stranded assignment so the node becomes eligible for normal
/// automatic dispatch again, bumping the per-node reclaim counter and the plan
/// version. Prior run history (heartbeats, checkpoints, details) is preserved;
/// only the assignment binding is released. Returns `false` when the item is
/// missing or not actually assigned.
pub fn reclaim_stranded_assignment(plan: &mut VersionedPlan, task_id: &str) -> bool {
    let Some(item) = plan.items.iter_mut().find(|item| item.id == task_id) else {
        return false;
    };
    if item.assigned_to.is_none() {
        return false;
    }
    let previous_assignee = item.assigned_to.take();
    let progress = plan.task_progress.entry(task_id.to_string()).or_default();
    progress.assigned_session_id = None;
    progress.dead_assignee_reclaims = Some(progress.dead_assignee_reclaims.unwrap_or(0) + 1);
    progress.checkpoint_summary = Some(format!(
        "assignment reclaimed: previous assignee {} is dead",
        previous_assignee.as_deref().unwrap_or("<unknown>")
    ));
    plan.version += 1;
    true
}

pub fn task_control_target_item_id(
    items: &[PlanItem],
    target_session: &str,
    action: TaskControlAction,
) -> Result<String, String> {
    let mut candidates: Vec<&PlanItem> = items
        .iter()
        .filter(|item| item.assigned_to.as_deref() == Some(target_session))
        .filter(|item| task_control_action_allows_status(action, &item.status))
        .collect();

    candidates.sort_by_key(|item| match item.status.as_str() {
        "running" | "running_stale" => 0,
        "queued" | "ready" | "pending" | "todo" => 1,
        "failed" | "stopped" | "crashed" => 2,
        "completed" | "done" => 3,
        _ => 4,
    });

    match candidates.as_slice() {
        [] => Err(format!(
            "No task assigned to '{}' can be {}. Provide task_id explicitly, or assign a task first.",
            target_session,
            action.as_str()
        )),
        [item] => Ok(item.id.clone()),
        [first, second, ..] if first.status != second.status => Ok(first.id.clone()),
        _ => Err(format!(
            "Multiple tasks assigned to '{}' can be {}: {}. Provide task_id explicitly.",
            target_session,
            action.as_str(),
            candidates
                .iter()
                .map(|item| item.id.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

pub fn explicit_task_blocked_reason(plan: &VersionedPlan, task_id: &str) -> Option<String> {
    let known_ids: HashSet<&str> = plan.items.iter().map(|item| item.id.as_str()).collect();
    let completed_ids = completed_item_ids(&plan.items);
    let completed_refs: HashSet<&str> = completed_ids.iter().map(String::as_str).collect();
    let cycle_ids: HashSet<String> = cycle_item_ids(&plan.items).into_iter().collect();

    let item = plan.items.iter().find(|item| item.id == task_id)?;
    let missing = missing_dependencies(item, &known_ids);
    if !missing.is_empty() {
        return Some(format!(
            "Task '{}' has missing dependencies: {}",
            item.id,
            missing.join(", ")
        ));
    }

    let unresolved = unresolved_dependencies(item, &known_ids, &completed_refs);
    if !unresolved.is_empty() {
        return Some(format!(
            "Task '{}' is still blocked by: {}",
            item.id,
            unresolved.join(", ")
        ));
    }

    if cycle_ids.contains(&item.id) {
        return Some(format!(
            "Task '{}' is part of a dependency cycle and is not runnable",
            item.id
        ));
    }

    None
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AssignmentAffinities {
    pub loads: HashMap<String, usize>,
    pub dependency_carryover: HashMap<String, usize>,
    pub metadata_carryover: HashMap<String, usize>,
}

pub fn assignment_affinities_for_task(
    plan: &VersionedPlan,
    task_id: &str,
) -> Result<AssignmentAffinities, String> {
    let loads = assignment_loads(plan);

    let Some(task) = plan.items.iter().find(|item| item.id == task_id) else {
        return Err(format!("Task '{}' not found in swarm plan", task_id));
    };

    let mut dependency_carryover = HashMap::<String, usize>::new();
    let mut metadata_carryover = HashMap::<String, usize>::new();
    for dependency_id in &task.blocked_by {
        if let Some(dep_item) = plan.items.iter().find(|item| item.id == *dependency_id)
            && let Some(owner) = dep_item.assigned_to.as_ref()
        {
            *dependency_carryover.entry(owner.clone()).or_default() += 1;
        }
        if let Some(progress) = plan.task_progress.get(dependency_id)
            && let Some(owner) = progress.assigned_session_id.as_ref()
        {
            *dependency_carryover.entry(owner.clone()).or_default() += 1;
        }
    }

    for item in &plan.items {
        let Some(owner) = item.assigned_to.as_ref() else {
            continue;
        };
        if item.id == task.id {
            continue;
        }
        if task
            .subsystem
            .as_ref()
            .zip(item.subsystem.as_ref())
            .is_some_and(|(left, right)| left == right)
        {
            *metadata_carryover.entry(owner.clone()).or_default() += 2;
        }
        if !task.file_scope.is_empty() && !item.file_scope.is_empty() {
            let overlap = task
                .file_scope
                .iter()
                .filter(|path| item.file_scope.contains(*path))
                .count();
            if overlap > 0 {
                *metadata_carryover.entry(owner.clone()).or_default() += overlap;
            }
        }
    }

    Ok(AssignmentAffinities {
        loads,
        dependency_carryover,
        metadata_carryover,
    })
}

#[cfg(test)]
mod tests;

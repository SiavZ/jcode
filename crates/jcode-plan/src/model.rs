// Purpose: Store task definitions, session assignments and progress and project separate plan and execution views.
// Invariants: Prune progress for removed task IDs and keep session references aligned across renames.
// Outbound module/file tree:
// crates/jcode-plan/src/model.rs
// ├── external: serde [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-plan/src/model.rs
// ├── crates/jcode-app-core/src/server/assignment_targets.rs
// ├── crates/jcode-app-core/src/server/comm_control.rs
// ├── crates/jcode-app-core/src/server/comm_control/assign.rs
// ├── crates/jcode-app-core/src/server/comm_control/dispatch.rs
// ├── crates/jcode-app-core/src/server/comm_control/handoff.rs
// ├── crates/jcode-app-core/src/server/comm_control/plan_changes.rs
// ├── crates/jcode-app-core/src/server/comm_control/task_control.rs
// ├── crates/jcode-app-core/src/server/comm_control/wake.rs
// ├── crates/jcode-app-core/src/server/comm_control_assigned.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/assign_blocked.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/assign_busy_skip.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/assign_double.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/assign_less_loaded.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/assign_next_dependency.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/assign_next_metadata.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/assign_ready_agent.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/assign_task.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/cancellation.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/client_attached_dispatch.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/overload.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/reassignment.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/resume_bookkeeping.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/retry_and_wake.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/task_control.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/usage_limit_resume.rs
// ├── crates/jcode-app-core/src/server/comm_plan.rs
// ├── crates/jcode-app-core/src/server/comm_plan/proposal.rs
// ├── crates/jcode-app-core/src/server/comm_plan_tests.rs
// ├── crates/jcode-app-core/src/server/comm_report_durability_tests.rs
// ├── crates/jcode-app-core/src/server/comm_session.rs
// ├── crates/jcode-app-core/src/server/comm_session/coordination.rs
// ├── crates/jcode-app-core/src/server/comm_session/spawn.rs
// ├── crates/jcode-app-core/src/server/comm_session_stop.rs
// ├── crates/jcode-app-core/src/server/comm_session_tests.rs
// ├── crates/jcode-app-core/src/server/comm_session_tests/admission.rs
// ├── crates/jcode-app-core/src/server/comm_sync/plan.rs
// ├── crates/jcode-app-core/src/server/group_transfer_tests.rs
// ├── crates/jcode-app-core/src/server/swarm.rs
// ├── crates/jcode-app-core/src/server/swarm/departure.rs
// ├── crates/jcode-app-core/src/server/swarm/plans.rs
// ├── crates/jcode-app-core/src/server/swarm/progress.rs
// ├── crates/jcode-app-core/src/server/swarm_cascade_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_owner_tests/salvage.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence_status_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence_tests/migration.rs
// ├── crates/jcode-app-core/src/server/swarm_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_tests/broadcasts.rs
// ├── crates/jcode-app-core/src/server/swarm_tests/departure.rs
// ├── crates/jcode-app-core/src/server/swarm_todo_link.rs
// ├── crates/jcode-app-core/src/server/swarm_todo_link/resync.rs
// ├── crates/jcode-app-core/src/server/swarm_todo_link/tests.rs
// ├── crates/jcode-app-core/src/server/swarm_todo_link/tests/assignments.rs
// ├── crates/jcode-plan/src/graph.rs
// ├── crates/jcode-plan/src/lib.rs
// ├── crates/jcode-plan/src/mermaid.rs
// ├── crates/jcode-plan/src/mermaid/tests.rs
// ├── crates/jcode-plan/src/tests.rs
// ├── crates/jcode-protocol/src/protocol_tests/comm_requests.rs
// ├── crates/jcode-protocol/src/protocol_tests/comm_responses.rs
// ├── crates/jcode-protocol/src/wire/agent_requests.rs
// ├── crates/jcode-protocol/src/wire/events/stream_events.rs
// ├── crates/jcode-tui-mermaid/examples/swarm_plan_stress.rs
// ├── crates/jcode-tui/src/tui/app/remote/session_persistence.rs
// └── crates/jcode-tui/src/tui/app/remote/swarm_plan_core.rs
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

/// Hard upper bound for one swarm's durable plan graph. A plan is coordination
/// state, not an append-only activity log; without a bound, repeated seed,
/// expand, inject, and approve calls can retain and broadcast thousands of
/// stale nodes forever. This is four times the live swarm-member cap and well
/// above normal plans while bounding server, disk, and per-client state.
pub const MAX_PLAN_ITEMS: usize = 1024;

/// A swarm plan item.
///
/// This is intentionally separate from session todos: plan data is shared at the
/// server/swarm level, while todos remain session-local.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PlanItem {
    pub content: String,
    pub status: String,
    pub priority: String,
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subsystem: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub file_scope: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocked_by: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assigned_to: Option<String>,
}

/// Durable progress associated with a swarm plan task.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct SwarmTaskProgress {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assigned_session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignment_summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assigned_at_unix_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at_unix_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_heartbeat_unix_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_checkpoint_unix_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkpoint_summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completed_at_unix_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stale_since_unix_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heartbeat_count: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkpoint_count: Option<u64>,
    /// How many times this node's assignment was reclaimed because its assignee
    /// session was dead (failed/stopped/crashed or gone). Caps automatic
    /// re-dispatch so a node whose workers keep dying cannot spawn workers
    /// forever; past the cap, explicit `retry`/`assign_task` remain the
    /// recovery paths.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dead_assignee_reclaims: Option<u32>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SwarmPlanItemSpec {
    pub id: String,
    pub content: String,
    pub priority: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subsystem: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub file_scope: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocked_by: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SwarmPlanDefinition {
    pub version: u64,
    pub participants: Vec<String>,
    pub items: Vec<SwarmPlanItemSpec>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SwarmExecutionItemState {
    pub task_id: String,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assigned_to: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<SwarmTaskProgress>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SwarmExecutionState {
    pub items: Vec<SwarmExecutionItemState>,
}

/// Versioned shared swarm plan state.
#[derive(Clone, Debug)]
pub struct VersionedPlan {
    pub items: Vec<PlanItem>,
    pub version: u64,
    /// Session ids that should receive this plan's updates.
    pub participants: HashSet<String>,
    /// Durable runtime task progress keyed by plan item id.
    pub task_progress: HashMap<String, SwarmTaskProgress>,
}

impl VersionedPlan {
    pub fn new() -> Self {
        Self {
            items: Vec::new(),
            version: 0,
            participants: HashSet::new(),
            task_progress: HashMap::new(),
        }
    }

    /// Replace the authoritative item set and discard side-map entries whose
    /// task ids no longer exist. Plan updates are snapshots, not an append-only
    /// log, so retaining progress or DAG metadata for removed items leaks state
    /// across every subsequent persistence and broadcast.
    pub fn replace_items(&mut self, items: Vec<PlanItem>) {
        self.items = items;
        self.prune_side_maps();
    }

    /// Remove task-scoped metadata that no longer belongs to a live plan item.
    pub fn prune_side_maps(&mut self) {
        let item_ids: HashSet<&str> = self.items.iter().map(|item| item.id.as_str()).collect();
        self.task_progress
            .retain(|task_id, _| item_ids.contains(task_id.as_str()));
    }

    /// Rewrite all durable references when a live client replaces its session
    /// id. This keeps ownership, task progress, and DAG planner affinity from
    /// accumulating dangling historical identities.
    pub fn rename_session(&mut self, old_session_id: &str, new_session_id: &str) {
        if self.participants.remove(old_session_id) {
            self.participants.insert(new_session_id.to_string());
        }
        for item in &mut self.items {
            if item.assigned_to.as_deref() == Some(old_session_id) {
                item.assigned_to = Some(new_session_id.to_string());
            }
        }
        for progress in self.task_progress.values_mut() {
            if progress.assigned_session_id.as_deref() == Some(old_session_id) {
                progress.assigned_session_id = Some(new_session_id.to_string());
            }
        }
    }

    pub fn plan_definition(&self) -> SwarmPlanDefinition {
        let mut participants: Vec<String> = self.participants.iter().cloned().collect();
        participants.sort();
        SwarmPlanDefinition {
            version: self.version,
            participants,
            items: self
                .items
                .iter()
                .map(|item| SwarmPlanItemSpec {
                    id: item.id.clone(),
                    content: item.content.clone(),
                    priority: item.priority.clone(),
                    subsystem: item.subsystem.clone(),
                    file_scope: item.file_scope.clone(),
                    blocked_by: item.blocked_by.clone(),
                })
                .collect(),
        }
    }

    pub fn execution_state(&self) -> SwarmExecutionState {
        SwarmExecutionState {
            items: self
                .items
                .iter()
                .map(|item| SwarmExecutionItemState {
                    task_id: item.id.clone(),
                    status: item.status.clone(),
                    assigned_to: item.assigned_to.clone(),
                    progress: self.task_progress.get(&item.id).cloned(),
                })
                .collect(),
        }
    }
}

impl Default for VersionedPlan {
    fn default() -> Self {
        Self::new()
    }
}

// Purpose: Share plan authorization, task snapshots and turn progress forwarding across swarm control handlers.
// Invariants: Require coordinator authority for plan dispatch, preserve restart history and retain the publication pin until accepted events drain.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/comm_control.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/turn_ownership.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/assignment_targets.rs
// ├── crates/jcode-app-core/src/server/comm_control/assign.rs
// ├── crates/jcode-app-core/src/server/comm_control/dispatch.rs
// ├── crates/jcode-app-core/src/server/comm_control/handoff.rs
// ├── crates/jcode-app-core/src/server/comm_control/plan_changes.rs
// ├── crates/jcode-app-core/src/server/comm_control/task_control.rs
// ├── crates/jcode-app-core/src/server/comm_control/wake.rs
// ├── crates/jcode-app-core/src/server/comm_control_assigned.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests.rs
// ├── crates/jcode-app-core/src/server/debug.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/swarm.rs
// ├── crates/jcode-app-core/src/server/swarm_event_history.rs
// ├── crates/jcode-app-core/src/server/swarm_mutation_state.rs
// ├── crates/jcode-app-core/src/server/swarm_status.rs
// ├── crates/jcode-app-core/src/server/swarm_text.rs
// ├── crates/jcode-app-core/src/server/worker_revive.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-plan/src/lib.rs
// ├── crates/jcode-plan/src/model.rs
// ├── crates/jcode-protocol/src/notifications.rs
// ├── crates/jcode-protocol/src/plan_status.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/comm_control.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_controls.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_swarm_work.rs
// ├── crates/jcode-app-core/src/server/client_lightweight_control.rs
// ├── crates/jcode-app-core/src/server/comm_control/assign.rs
// ├── crates/jcode-app-core/src/server/comm_control/dispatch.rs
// ├── crates/jcode-app-core/src/server/comm_control/handoff.rs
// ├── crates/jcode-app-core/src/server/comm_control/task_control.rs
// ├── crates/jcode-app-core/src/server/comm_control/wake.rs
// ├── crates/jcode-app-core/src/server/comm_control_assigned.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/assign_double.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/auto_worker_filter.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/progress_publication.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/task_control.rs
// └── crates/jcode-app-core/src/server/lightweight_work.rs
use super::swarm::{
    now_unix_ms, swarm_task_heartbeat_interval, swarm_task_stale_after, touch_swarm_task_progress,
};
use super::swarm_mutation_state::{
    PersistedSwarmMutationResponse, begin_or_join_in_flight as begin_swarm_mutation_no_replay,
    begin_or_replay as begin_swarm_mutation_or_replay,
    finish_request as finish_swarm_mutation_request, request_key as swarm_mutation_request_key,
};
use super::{
    ClientConnectionInfo, SwarmEvent, SwarmEventType, SwarmMember, SwarmMutationRuntime,
    SwarmState, SwarmTaskProgress, VersionedPlan, broadcast_swarm_plan,
    broadcast_swarm_plan_with_previous, broadcast_swarm_status, persist_swarm_state_for,
    queue_soft_interrupt_for_session, record_swarm_event, set_member_task_label, truncate_detail,
    update_member_status, update_member_status_with_report,
};
use crate::agent::Agent;
use crate::plan::{
    TaskControlAction, assignment_affinities_for_task, assignment_loads,
    build_control_assignment_text, combine_assignment_text, explicit_task_blocked_reason,
    next_unassigned_runnable_item_id, task_control_action_allows_status, task_control_status_error,
    task_control_target_item_id,
};
use crate::protocol::{NotificationType, PlanGraphStatus, ServerEvent};
use jcode_agent_runtime::SoftInterruptSource;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use tokio::sync::{Mutex, RwLock, broadcast, mpsc, watch};

use super::SessionAgents;

#[path = "assignment_targets.rs"]
mod assignment_targets;
#[cfg(test)]
use assignment_targets::{
    filter_swarm_agent_candidates, is_drivable_auto_worker, member_has_active_assignment,
    select_and_claim_auto_target,
};
use assignment_targets::{
    next_runnable_task_id_reclaiming_stranded, release_auto_assign_claim,
    resolve_assignment_target_for_task, resolve_assignment_target_session,
};

mod assign;
mod dispatch;
mod handoff;
mod plan_changes;
mod task_control;
mod wake;
pub(super) use assign::{handle_comm_assign_next, handle_comm_assign_task};
use dispatch::{AssignDedupMode, handle_comm_assign_task_with_mode};
pub(super) use plan_changes::{close_reporter_task_on_terminal_report, handle_comm_assign_role};
pub(super) use task_control::handle_comm_task_control;

/// A double-assignment conflict: the task is already assigned and its
/// assignee shows recent activity.
struct ActiveAssignmentConflict {
    assignee: String,
    active_ago_ms: u64,
}

/// Guard predicate for double assignment.
///
/// Returns `Some(conflict)` when a direct `assign_task` must be rejected
/// because the item is already assigned and actively worked: it carries an
/// assignee, its status is in-flight (`queued`/`running`, not stale and not
/// terminal), and the assignment shows activity (heartbeat, start, or the
/// assignment itself) within `active_within_ms`.
///
/// Everything else stays assignable so legitimate recovery keeps working:
/// unassigned items, terminal items (explicit re-open), `running_stale` items
/// (the stale-assignee path), and assigned items whose last activity is older
/// than the window (the sweep just has not flipped them to stale yet). An
/// assigned item with no recorded activity at all is treated as stale,
/// mirroring `refresh_swarm_task_staleness`.
fn active_assignment_conflict(
    status: &str,
    assigned_to: Option<&str>,
    progress: Option<&SwarmTaskProgress>,
    now_ms: u64,
    active_within_ms: u64,
) -> Option<ActiveAssignmentConflict> {
    let assignee = assigned_to?;
    if !matches!(status, "queued" | "running") {
        return None;
    }
    let last_activity_ms = progress.and_then(|progress| {
        progress
            .last_heartbeat_unix_ms
            .or(progress.started_at_unix_ms)
            .or(progress.assigned_at_unix_ms)
    })?;
    let active_ago_ms = now_ms.saturating_sub(last_activity_ms);
    (active_ago_ms < active_within_ms).then(|| ActiveAssignmentConflict {
        assignee: assignee.to_string(),
        active_ago_ms,
    })
}

/// Rejection message for [`active_assignment_conflict`], naming the current
/// assignee and pointing at the explicit takeover paths.
fn active_assignment_error(task_id: &str, conflict: &ActiveAssignmentConflict) -> String {
    format!(
        "Task '{}' is already assigned to '{}' (active {}s ago); refusing to double-assign. \
         Use task_control reassign/replace to take over (the displaced worker is told to stand \
         down), retry to re-dispatch to the same assignee, or wait for the assignment to finish \
         or go stale.",
        task_id,
        conflict.assignee,
        conflict.active_ago_ms / 1000
    )
}

/// A turn may complete only a task still running under its assignment.
fn turn_end_should_auto_complete(status: &str) -> bool {
    matches!(status, "running" | "running_stale")
}

#[derive(Clone, Debug)]
struct TaskSnapshot {
    content: String,
    status: String,
    assigned_to: Option<String>,
    progress: Option<SwarmTaskProgress>,
}

async fn task_snapshot_for(
    swarm_id: &str,
    task_id: &str,
    swarm_plans: &Arc<RwLock<HashMap<String, VersionedPlan>>>,
) -> Option<TaskSnapshot> {
    let plans = swarm_plans.read().await;
    let plan = plans.get(swarm_id)?;
    let item = plan.items.iter().find(|item| item.id == task_id)?;
    Some(TaskSnapshot {
        content: item.content.clone(),
        status: item.status.clone(),
        assigned_to: item.assigned_to.clone(),
        progress: plan.task_progress.get(task_id).cloned(),
    })
}

async fn plan_graph_status_for(
    swarm_id: &str,
    swarm_plans: &Arc<RwLock<HashMap<String, VersionedPlan>>>,
) -> PlanGraphStatus {
    let plans = swarm_plans.read().await;
    let plan = plans.get(swarm_id);
    if let Some(plan) = plan {
        PlanGraphStatus::from_versioned_plan(swarm_id, plan, Some(8), Vec::new())
    } else {
        PlanGraphStatus::empty_for_swarm(swarm_id)
    }
}

/// Re-queue a task on its existing assignee for a task-control restart
/// (currently only `resume` of a running/stale task reaches this).
///
/// The prior run's history (`started_at`, heartbeats, checkpoints, last
/// detail) is preserved rather than replaced: the requeue is a lifecycle
/// transition of the same assignment, and wiping the record would blind
/// staleness monitors and salvage flows to everything the previous run did.
/// Only the assignment-scoped fields are refreshed, and the terminal/stale
/// markers are cleared because the task is queued again.
async fn requeue_existing_assignment(
    swarm_id: &str,
    req_session_id: &str,
    assignee_session: &str,
    task_id: &str,
    assignment_summary: String,
    swarm_plans: &Arc<RwLock<HashMap<String, VersionedPlan>>>,
) -> Option<(String, HashSet<String>, usize)> {
    let now_ms = now_unix_ms();
    let mut plans = swarm_plans.write().await;
    let plan = plans.get_mut(swarm_id)?;
    let item = plan.items.iter_mut().find(|item| item.id == task_id)?;
    item.assigned_to = Some(assignee_session.to_string());
    item.status = "queued".to_string();
    let progress = plan.task_progress.entry(task_id.to_string()).or_default();
    progress.assigned_session_id = Some(assignee_session.to_string());
    progress.assignment_summary = Some(truncate_detail(&assignment_summary, 120));
    progress.assigned_at_unix_ms = Some(now_ms);
    progress.completed_at_unix_ms = None;
    progress.stale_since_unix_ms = None;
    plan.version += 1;
    plan.participants.insert(req_session_id.to_string());
    plan.participants.insert(assignee_session.to_string());
    Some((
        item.content.clone(),
        plan.participants.clone(),
        plan.items.len(),
    ))
}

async fn active_swarm_member(
    session_id: &str,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
) -> Option<SwarmMember> {
    let members = swarm_members.read().await;
    members.get(session_id).cloned()
}

/// Live agent for `session_id`, restoring a headless worker from disk when its
/// agent is not loaded (for example a worker that failed before a reload).
async fn task_agent_session(
    session_id: &str,
    sessions: &SessionAgents,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
) -> Option<Arc<Mutex<Agent>>> {
    super::worker_revive::live_or_revived_agent(session_id, sessions, swarm_members).await
}

async fn task_id_for_target_session(
    swarm_id: &str,
    target_session: &str,
    action: TaskControlAction,
    swarm_plans: &Arc<RwLock<HashMap<String, VersionedPlan>>>,
) -> Result<String, String> {
    let plans = swarm_plans.read().await;
    let Some(plan) = plans.get(swarm_id) else {
        return Err("No swarm plan exists for this swarm.".to_string());
    };
    task_control_target_item_id(&plan.items, target_session, action)
}

#[path = "comm_control_assigned.rs"]
mod assigned;
use assigned::spawn_assigned_task_run;

/// A cancellation-safe progress tap. Its task retains the scoped channel and a
/// publication pin until every accepted raw event is forwarded.
struct TaskProgressEvents {
    tx: mpsc::UnboundedSender<ServerEvent>,
    close: Option<tokio::sync::oneshot::Sender<()>>,
    task: Option<tokio::task::JoinHandle<()>>,
}

impl TaskProgressEvents {
    fn sender(&self) -> mpsc::UnboundedSender<ServerEvent> {
        self.tx.clone()
    }

    async fn finish(mut self) {
        self.close.take();
        if let Some(task) = self.task.take()
            && let Err(error) = task.await
        {
            crate::logging::warn(&format!("Task progress event drain failed: {error}"));
        }
    }
}

impl Drop for TaskProgressEvents {
    fn drop(&mut self) {
        self.close.take();
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "task progress fanout needs plan state, swarm membership, and event sinks together"
)]
fn task_progress_event_sender(
    durable_publication: Arc<super::swarm::TurnPublication>,
    session_id: String,
    swarm_id: String,
    task_id: String,
    swarm_members: Arc<RwLock<HashMap<String, SwarmMember>>>,
    swarms_by_id: Arc<RwLock<HashMap<String, HashSet<String>>>>,
    swarm_plans: Arc<RwLock<HashMap<String, VersionedPlan>>>,
    swarm_coordinators: Arc<RwLock<HashMap<String, String>>>,
    event_history: Arc<RwLock<std::collections::VecDeque<SwarmEvent>>>,
    event_counter: Arc<std::sync::atomic::AtomicU64>,
    swarm_event_tx: broadcast::Sender<SwarmEvent>,
    events: Arc<super::state::TurnEventChannel>,
    publication: crate::agent::TurnPublicationPin,
) -> TaskProgressEvents {
    let (tx, mut rx) = mpsc::unbounded_channel::<ServerEvent>();
    let (close, mut closed) = tokio::sync::oneshot::channel();
    let task = tokio::spawn(async move {
        let _publication = publication;
        let output = events.sender();
        let mut closing = false;
        while let Some(event) = if closing {
            rx.recv().await
        } else {
            tokio::select! {
                biased;
                _ = &mut closed => { closing = true; rx.close(); rx.recv().await }
                event = rx.recv() => event,
            }
        } {
            if !durable_publication
                .publish_start(async {
                    let (detail, checkpoint_summary) = match &event {
                        ServerEvent::StatusDetail { detail } => (Some(detail.clone()), None),
                        ServerEvent::ToolStart { name, .. } => {
                            let summary = format!("tool start: {name}");
                            (Some(summary.clone()), Some(summary))
                        }
                        ServerEvent::ToolDone { name, error, .. } => {
                            let summary = if error.is_some() {
                                format!("tool error: {name}")
                            } else {
                                format!("tool done: {name}")
                            };
                            (Some(summary.clone()), Some(summary))
                        }
                        _ => (None, None),
                    };

                    if detail.is_some() || checkpoint_summary.is_some() {
                        let revived = touch_swarm_task_progress(
                            &swarm_id,
                            &task_id,
                            Some(&session_id),
                            detail.clone(),
                            checkpoint_summary,
                            &swarm_members,
                            &swarms_by_id,
                            &swarm_plans,
                            &swarm_coordinators,
                        )
                        .await;
                        if let Some(detail) = detail {
                            update_member_status(
                                &session_id,
                                "running",
                                Some(truncate_detail(&detail, 120)),
                                &swarm_members,
                                &swarms_by_id,
                                Some(&event_history),
                                Some(&event_counter),
                                Some(&swarm_event_tx),
                            )
                            .await;
                        }
                        if revived {
                            broadcast_swarm_plan(
                                &swarm_id,
                                Some("task_heartbeat".to_string()),
                                &swarm_plans,
                                &swarm_members,
                                &swarms_by_id,
                            )
                            .await;
                        }
                    }

                    let _ = output.send(event);
                })
                .await
            {
                break;
            }
        }
        // Keep the scoped channel alive through the tap drain, including abort.
        drop(events);
    });
    TaskProgressEvents {
        tx,
        close: Some(close),
        task: Some(task),
    }
}

pub(super) async fn handle_client_debug_command(
    id: u64,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
) {
    let _ = client_event_tx.send(ServerEvent::Error {
        id,
        message: "ClientDebugCommand is for internal use only".to_string(),
        retry_after_secs: None,
        server_resumes: false,
    });
}

pub(super) fn handle_client_debug_response(
    id: u64,
    output: String,
    client_debug_response_tx: &broadcast::Sender<(u64, String)>,
) {
    let _ = client_debug_response_tx.send((id, output));
}

/// Authorize a session to drive task dispatch for its swarm plan.
///
/// Only the swarm coordinator may drive dispatch. Returns the swarm id when the
/// caller is the coordinator.
async fn require_plan_driver_swarm(
    id: u64,
    req_session_id: &str,
    permission_error: &str,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
    _swarm_plans: &Arc<RwLock<HashMap<String, VersionedPlan>>>,
    swarm_coordinators: &Arc<RwLock<HashMap<String, String>>>,
) -> Option<String> {
    let swarm_id = {
        let members = swarm_members.read().await;
        members
            .get(req_session_id)
            .and_then(|member| member.swarm_id.clone())
    };
    let Some(swarm_id) = swarm_id else {
        let _ = client_event_tx.send(ServerEvent::Error {
            id,
            message: "Not in a swarm.".to_string(),
            retry_after_secs: None,
            server_resumes: false,
        });
        return None;
    };

    let is_coordinator = {
        let coordinators = swarm_coordinators.read().await;
        coordinators
            .get(&swarm_id)
            .map(|coordinator| coordinator == req_session_id)
            .unwrap_or(false)
    };
    if is_coordinator {
        return Some(swarm_id);
    }

    let _ = client_event_tx.send(ServerEvent::Error {
        id,
        message: permission_error.to_string(),
        retry_after_secs: None,
        server_resumes: false,
    });
    None
}

#[cfg(test)]
#[path = "comm_control_tests.rs"]
mod tests;

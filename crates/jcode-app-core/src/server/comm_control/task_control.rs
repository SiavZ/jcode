// Purpose: Route start, wake, resume, retry and transfer requests using the current plan and assignee.
// Invariants: Check ownership and status before dispatch and preserve plan state when a busy worker rejects resume.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/comm_control/task_control.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/comm_control.rs
// ├── crates/jcode-app-core/src/server/comm_control/dispatch.rs
// ├── crates/jcode-app-core/src/server/comm_control/handoff.rs
// ├── crates/jcode-app-core/src/server/comm_control/wake.rs
// ├── crates/jcode-app-core/src/server/comm_control_assigned.rs
// ├── crates/jcode-app-core/src/server/debug.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/swarm.rs
// ├── crates/jcode-app-core/src/server/swarm_mutation_state.rs
// ├── crates/jcode-plan/src/lib.rs
// ├── crates/jcode-plan/src/model.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/comm_control/task_control.rs
// ├── crates/jcode-app-core/src/server/comm_control.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/reassignment.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/retry_and_wake.rs
// └── crates/jcode-app-core/src/server/comm_control_tests/task_control.rs
use super::wake::{
    action_wakes_without_plan, requester_owns_target, target_has_plan_assignment,
    wake_session_without_plan,
};
use super::*;
use crate::server::state::send_event_to_targets;

#[expect(
    clippy::too_many_arguments,
    reason = "task control checks assignment state, delivery, and safe recovery paths together"
)]
pub(in crate::server) async fn handle_comm_task_control(
    id: u64,
    req_session_id: String,
    action: String,
    task_id: String,
    target_session: Option<String>,
    message: Option<String>,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
    sessions: &SessionAgents,
    soft_interrupt_queues: &crate::server::SessionInterruptQueues,
    client_connections: &Arc<RwLock<HashMap<String, ClientConnectionInfo>>>,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
    swarms_by_id: &Arc<RwLock<HashMap<String, HashSet<String>>>>,
    swarm_plans: &Arc<RwLock<HashMap<String, VersionedPlan>>>,
    swarm_coordinators: &Arc<RwLock<HashMap<String, String>>>,
    event_history: &Arc<RwLock<std::collections::VecDeque<SwarmEvent>>>,
    event_counter: &Arc<std::sync::atomic::AtomicU64>,
    swarm_event_tx: &broadcast::Sender<SwarmEvent>,
    swarm_mutation_runtime: &SwarmMutationRuntime,
) {
    let Some(action) = TaskControlAction::parse(&action) else {
        send_event_to_targets([client_event_tx], ServerEvent::Error {
            id,
            message: "Unknown task control action. Use start, wake, resume, retry, reassign, replace, or salvage.".to_string(),
            retry_after_secs: None,
            server_resumes: false,
        });
        return;
    };

    // Workers spawned directly (without a plan) have no task to resume, but
    // their owner still needs a reliable way to rouse an idle or failed one.
    // The spawner (any ancestor in the report-back chain) owns its subtree,
    // exactly like `stop`, so it may wake/resume/retry its own workers even
    // when it does not hold the swarm coordinator slot. That slot can be lost
    // across a server reload, which used to strand every worker with
    // "Only the coordinator can control assigned tasks".
    if task_id.trim().is_empty()
        && action_wakes_without_plan(action)
        && let Some(target) = target_session.as_deref()
        && let Some(owner_swarm_id) =
            requester_owns_target(&req_session_id, target, swarm_members).await
        && !target_has_plan_assignment(&owner_swarm_id, target, swarm_members, swarm_plans).await
    {
        wake_session_without_plan(
            id,
            &req_session_id,
            &owner_swarm_id,
            target,
            message.as_deref(),
            client_event_tx,
            sessions,
            soft_interrupt_queues,
            swarm_members,
            swarms_by_id,
            event_history,
            event_counter,
            swarm_event_tx,
        )
        .await;
        return;
    }

    let swarm_id = match require_plan_driver_swarm(
        id,
        &req_session_id,
        "Only the coordinator can control assigned tasks.",
        client_event_tx,
        swarm_members,
        swarm_plans,
        swarm_coordinators,
    )
    .await
    {
        Some(swarm_id) => swarm_id,
        None => return,
    };

    // Workers spawned directly (without a plan) have no task to resume, but
    // the coordinator still needs a reliable way to rouse an idle one. Treat
    // wake/resume/start on a target session with no plan-assigned task as a
    // direct session wake instead of failing with "No swarm plan exists".
    if task_id.trim().is_empty()
        && action_wakes_without_plan(action)
        && let Some(target) = target_session.as_deref()
        && !target_has_plan_assignment(&swarm_id, target, swarm_members, swarm_plans).await
    {
        wake_session_without_plan(
            id,
            &req_session_id,
            &swarm_id,
            target,
            message.as_deref(),
            client_event_tx,
            sessions,
            soft_interrupt_queues,
            swarm_members,
            swarms_by_id,
            event_history,
            event_counter,
            swarm_event_tx,
        )
        .await;
        return;
    }

    let task_id = if task_id.trim().is_empty() {
        let Some(target_session) = target_session.as_deref() else {
            send_event_to_targets(
                [client_event_tx],
                ServerEvent::Error {
                    id,
                    message: format!(
                        "task_id is required for {} unless target_session uniquely identifies an assigned task.",
                        action.as_str()
                    ),
                    retry_after_secs: None,
                    server_resumes: false,
                },
            );
            return;
        };
        match task_id_for_target_session(&swarm_id, target_session, action, swarm_plans).await {
            Ok(task_id) => task_id,
            Err(message) => {
                send_event_to_targets(
                    [client_event_tx],
                    ServerEvent::Error {
                        id,
                        message,
                        retry_after_secs: None,
                        server_resumes: false,
                    },
                );
                return;
            }
        }
    } else {
        task_id
    };

    let Some(snapshot) = task_snapshot_for(&swarm_id, &task_id, swarm_plans).await else {
        send_event_to_targets(
            [client_event_tx],
            ServerEvent::Error {
                id,
                message: format!("Task '{}' not found in swarm plan", task_id),
                retry_after_secs: None,
                server_resumes: false,
            },
        );
        return;
    };

    if !task_control_action_allows_status(action, &snapshot.status) {
        send_event_to_targets(
            [client_event_tx],
            ServerEvent::Error {
                id,
                message: task_control_status_error(action, &snapshot.status, &task_id),
                retry_after_secs: None,
                server_resumes: false,
            },
        );
        return;
    }

    let current_assignee = snapshot.assigned_to.clone();
    let require_assignee = matches!(
        action,
        TaskControlAction::Start
            | TaskControlAction::Wake
            | TaskControlAction::Resume
            | TaskControlAction::Retry
            | TaskControlAction::Replace
            | TaskControlAction::Salvage
            | TaskControlAction::Reassign
    );
    if require_assignee && current_assignee.is_none() {
        send_event_to_targets(
            [client_event_tx],
            ServerEvent::Error {
                id,
                message: format!(
                    "Task '{}' is not currently assigned. Use assign_task to create the first assignment.",
                    task_id
                ),
                retry_after_secs: None,
                server_resumes: false,
            },
        );
        return;
    }

    match action {
        TaskControlAction::Start | TaskControlAction::Wake | TaskControlAction::Resume => {
            let Some(assignee) = current_assignee.clone() else {
                send_event_to_targets(
                    [client_event_tx],
                    ServerEvent::Error {
                        id,
                        message: format!(
                            "Task '{}' no longer has an assignee. Use assign_task to create the first assignment.",
                            task_id
                        ),
                        retry_after_secs: None,
                        server_resumes: false,
                    },
                );
                return;
            };
            if let Some(ref requested_target) = target_session
                && requested_target != &assignee
            {
                send_event_to_targets(
                    [client_event_tx],
                    ServerEvent::Error {
                        id,
                        message: format!(
                            "Task '{}' is assigned to '{}', not '{}'. Use reassign or replace to change ownership.",
                            task_id, assignee, requested_target
                        ),
                        retry_after_secs: None,
                        server_resumes: false,
                    },
                );
                return;
            }

            let assignment_text =
                build_control_assignment_text(action, &snapshot.content, message.as_deref());
            // Validate the assignee is actually available BEFORE mutating any
            // plan state. Resuming a plain-'running' task used to requeue it
            // (flipping it to 'queued' and rewriting its progress record)
            // first and only then discover the agent was missing or busy,
            // leaving a live task falsely queued with its run history mangled
            // even though the request was rejected.
            let Some(agent_arc) = task_agent_session(&assignee, sessions, swarm_members).await
            else {
                send_event_to_targets(
                    [client_event_tx],
                    ServerEvent::Error {
                        id,
                        message: format!(
                            "Assigned session '{}' is not available. Use replace or salvage to move the task to another agent.",
                            assignee
                        ),
                        retry_after_secs: None,
                        server_resumes: false,
                    },
                );
                return;
            };
            let Some(_member) = active_swarm_member(&assignee, swarm_members).await else {
                send_event_to_targets(
                    [client_event_tx],
                    ServerEvent::Error {
                        id,
                        message: format!(
                            "Assigned session '{}' is no longer in the swarm. Use replace or salvage to move the task.",
                            assignee
                        ),
                        retry_after_secs: None,
                        server_resumes: false,
                    },
                );
                return;
            };

            let agent_is_idle = match agent_arc.try_lock() {
                Ok(guard) => {
                    drop(guard);
                    true
                }
                Err(_) => false,
            };

            if agent_is_idle {
                if snapshot.status != "queued"
                    && requeue_existing_assignment(
                        &swarm_id,
                        &req_session_id,
                        &assignee,
                        &task_id,
                        assignment_text.clone(),
                        swarm_plans,
                    )
                    .await
                    .is_some()
                {
                    let swarm_state = SwarmState {
                        members: Arc::clone(swarm_members),
                        swarms_by_id: Arc::clone(swarms_by_id),
                        plans: Arc::clone(swarm_plans),
                        coordinators: Arc::clone(swarm_coordinators),
                    };
                    persist_swarm_state_for(&swarm_id, &swarm_state).await;
                    broadcast_swarm_plan(
                        &swarm_id,
                        Some(format!("task_{}", action.as_str())),
                        swarm_plans,
                        swarm_members,
                        swarms_by_id,
                    )
                    .await;
                }

                spawn_assigned_task_run(
                    agent_arc,
                    assignee.clone(),
                    swarm_id.clone(),
                    task_id.clone(),
                    assignment_text,
                    Arc::clone(swarm_members),
                    Arc::clone(swarms_by_id),
                    Arc::clone(swarm_plans),
                    Arc::clone(swarm_coordinators),
                    Arc::clone(event_history),
                    Arc::clone(event_counter),
                    swarm_event_tx.clone(),
                );
                let summary = plan_graph_status_for(&swarm_id, swarm_plans).await;
                send_event_to_targets(
                    [client_event_tx],
                    ServerEvent::CommTaskControlResponse {
                        id,
                        action: action.as_str().to_string(),
                        task_id: task_id.clone(),
                        target_session: Some(assignee.clone()),
                        status: "running".to_string(),
                        summary,
                    },
                );
                return;
            }

            if action == TaskControlAction::Wake {
                let wake_message = format!(
                    "Coordinator requested you wake and continue task '{}'.\n\n{}",
                    task_id, assignment_text
                );
                crate::server::background_tasks::queue_wake(
                    &assignee,
                    wake_message,
                    SoftInterruptSource::PeerMessage,
                    sessions,
                    soft_interrupt_queues,
                    crate::server::live_turn::LiveTurnSwarmContext::new(
                        swarm_members,
                        swarms_by_id,
                        event_history,
                        event_counter,
                        swarm_event_tx,
                    ),
                )
                .await;
                let summary = plan_graph_status_for(&swarm_id, swarm_plans).await;
                send_event_to_targets(
                    [client_event_tx],
                    ServerEvent::CommTaskControlResponse {
                        id,
                        action: action.as_str().to_string(),
                        task_id: task_id.clone(),
                        target_session: Some(assignee.clone()),
                        status: "queued".to_string(),
                        summary,
                    },
                );
            } else {
                send_event_to_targets(
                    [client_event_tx],
                    ServerEvent::Error {
                        id,
                        message: format!(
                            "Assigned session '{}' is currently busy. Use wake to queue the task, or retry once the agent is idle.",
                            assignee
                        ),
                        retry_after_secs: Some(1),
                        server_resumes: false,
                    },
                );
            }
        }
        TaskControlAction::Retry => {
            let Some(assignee) = current_assignee.clone() else {
                send_event_to_targets(
                    [client_event_tx],
                    ServerEvent::Error {
                        id,
                        message: format!(
                            "Task '{}' no longer has an assignee. Use assign_task to create the first assignment.",
                            task_id
                        ),
                        retry_after_secs: None,
                        server_resumes: false,
                    },
                );
                return;
            };
            let retry_note = message.as_ref().map_or_else(
                || "Retry this assignment.".to_string(),
                |extra| {
                    format!(
                        "Retry this assignment.\n\nAdditional coordinator instructions:\n{}",
                        extra
                    )
                },
            );
            handle_comm_assign_task_with_mode(
                id,
                req_session_id,
                Some(assignee),
                Some(task_id),
                Some(retry_note),
                AssignDedupMode::AlwaysDispatch,
                client_event_tx,
                sessions,
                soft_interrupt_queues,
                client_connections,
                swarm_members,
                swarms_by_id,
                swarm_plans,
                swarm_coordinators,
                event_history,
                event_counter,
                swarm_event_tx,
                swarm_mutation_runtime,
            )
            .await;
        }
        TaskControlAction::Reassign | TaskControlAction::Replace | TaskControlAction::Salvage => {
            handoff::transfer_assignment(
                id,
                req_session_id,
                action,
                swarm_id,
                snapshot,
                task_id,
                target_session,
                message,
                client_event_tx,
                sessions,
                soft_interrupt_queues,
                client_connections,
                swarm_members,
                swarms_by_id,
                swarm_plans,
                swarm_coordinators,
                event_history,
                event_counter,
                swarm_event_tx,
                swarm_mutation_runtime,
            )
            .await;
        }
    }
}

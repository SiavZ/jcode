// Purpose: Apply swarm role assignments and close open tasks reported by their assignee.
// Invariants: Check coordinator authority before a role change and restrict terminal reports to the reporting worker’s active items.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/comm_control/plan_changes.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/swarm.rs
// ├── crates/jcode-app-core/src/server/swarm_event_history.rs
// ├── crates/jcode-app-core/src/server/swarm_mutation_state.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-plan/src/model.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/comm_control/plan_changes.rs
// ├── crates/jcode-app-core/src/server/comm_control.rs
// └── crates/jcode-app-core/src/server/comm_control_tests/client_attached_dispatch.rs
use super::*;
use crate::server::state::send_event_to_targets;

#[expect(
    clippy::too_many_arguments,
    reason = "role assignment coordinates sessions, swarm membership, coordinators, and event history"
)]
pub(in crate::server) async fn handle_comm_assign_role(
    id: u64,
    req_session_id: String,
    target_session: String,
    role: String,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
    sessions: &SessionAgents,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
    swarms_by_id: &Arc<RwLock<HashMap<String, HashSet<String>>>>,
    swarm_coordinators: &Arc<RwLock<HashMap<String, String>>>,
    swarm_plans: &Arc<RwLock<HashMap<String, VersionedPlan>>>,
    event_history: &Arc<RwLock<std::collections::VecDeque<SwarmEvent>>>,
    event_counter: &Arc<std::sync::atomic::AtomicU64>,
    swarm_event_tx: &broadcast::Sender<SwarmEvent>,
    swarm_mutation_runtime: &SwarmMutationRuntime,
) {
    let (swarm_id, is_coordinator) = {
        let members = swarm_members.read().await;
        let swarm_id = members
            .get(&req_session_id)
            .and_then(|member| member.swarm_id.clone());

        let is_coordinator = if let Some(ref sid) = swarm_id {
            let coordinators = swarm_coordinators.read().await;
            let current_coordinator = coordinators.get(sid).cloned();
            drop(coordinators);

            crate::logging::info(&format!(
                "[CommAssignRole] req={} target={} role={} swarm={} current_coord={:?}",
                req_session_id, target_session, role, sid, current_coordinator
            ));

            if current_coordinator.as_deref() == Some(req_session_id.as_str()) {
                true
            } else if role == "coordinator" && target_session == req_session_id {
                drop(members);
                if let Some(ref coord_id) = current_coordinator {
                    let (channel_closed, coord_is_headless) = {
                        let members = swarm_members.read().await;
                        members
                            .get(coord_id)
                            .map(|member| (member.event_tx.is_closed(), member.is_headless))
                            .unwrap_or((true, false))
                    };
                    let not_in_sessions = !sessions.read().await.contains_key(coord_id);
                    channel_closed || not_in_sessions || coord_is_headless
                } else {
                    true
                }
            } else {
                false
            }
        } else {
            false
        };
        (swarm_id, is_coordinator)
    };

    if !is_coordinator {
        send_event_to_targets([client_event_tx], ServerEvent::Error {
            id,
            message: "Only the coordinator can assign roles. (Tip: if the coordinator has disconnected, use assign_role with target_session set to your own session ID to self-promote.)".to_string(),
            retry_after_secs: None,
            server_resumes: false,
        });
        return;
    }

    let swarm_id = match swarm_id {
        Some(swarm_id) => swarm_id,
        None => {
            send_event_to_targets(
                [client_event_tx],
                ServerEvent::Error {
                    id,
                    message: "Not in a swarm.".to_string(),
                    retry_after_secs: None,
                    server_resumes: false,
                },
            );
            return;
        }
    };

    let mutation_key = swarm_mutation_request_key(
        &req_session_id,
        "assign_role",
        &[swarm_id.clone(), target_session.clone(), role.clone()],
    );
    let Some(mutation_state) = begin_swarm_mutation_or_replay(
        swarm_mutation_runtime,
        &mutation_key,
        "assign_role",
        &req_session_id,
        id,
        client_event_tx,
    )
    .await
    else {
        return;
    };

    {
        let mut members = swarm_members.write().await;
        if let Some(member) = members.get_mut(&target_session) {
            member.role = role.clone();
        } else {
            finish_swarm_mutation_request(
                swarm_mutation_runtime,
                &mutation_state,
                PersistedSwarmMutationResponse::Error {
                    message: format!("Unknown session '{}'", target_session),
                    retry_after_secs: None,
                },
            )
            .await;
            return;
        }
    }

    if role == "coordinator" {
        {
            let mut coordinators = swarm_coordinators.write().await;
            coordinators.insert(swarm_id.clone(), target_session.clone());
        }
        let mut members = swarm_members.write().await;
        if let Some(member) = members.get_mut(&req_session_id)
            && member.session_id != target_session
        {
            member.role = "agent".to_string();
        }
    }

    let swarm_state = SwarmState {
        members: Arc::clone(swarm_members),
        swarms_by_id: Arc::clone(swarms_by_id),
        plans: Arc::clone(swarm_plans),
        coordinators: Arc::clone(swarm_coordinators),
    };
    persist_swarm_state_for(&swarm_id, &swarm_state).await;

    broadcast_swarm_status(&swarm_id, swarm_members, swarms_by_id).await;
    record_swarm_event(
        event_history,
        event_counter,
        swarm_event_tx,
        req_session_id,
        None,
        Some(swarm_id),
        SwarmEventType::Notification {
            notification_type: "role_assignment".to_string(),
            message: format!("{} -> {}", target_session, role),
        },
    )
    .await;
    finish_swarm_mutation_request(
        swarm_mutation_runtime,
        &mutation_state,
        PersistedSwarmMutationResponse::Done,
    )
    .await;
}

/// Close the reporter's own open plan task when it sends a terminal report.
///
/// Client-attached assignees run their turn in the client, so no server-side
/// turn-end hook marks their task done. A `completed`/`done` report closes the
/// task as done and a `failed` report closes it as failed. Only tasks assigned
/// to the reporter and still queued/running are touched.
pub(in crate::server) async fn close_reporter_task_on_terminal_report(
    req_session_id: &str,
    status: &str,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
    swarms_by_id: &Arc<RwLock<HashMap<String, HashSet<String>>>>,
    swarm_plans: &Arc<RwLock<HashMap<String, VersionedPlan>>>,
    swarm_coordinators: &Arc<RwLock<HashMap<String, String>>>,
) {
    let new_status = match status.trim().to_ascii_lowercase().as_str() {
        "completed" | "done" => "done",
        "failed" => "failed",
        _ => return,
    };
    let Some(swarm_id) = swarm_members
        .read()
        .await
        .get(req_session_id)
        .and_then(|member| member.swarm_id.clone())
    else {
        return;
    };
    let previous_items;
    {
        let mut plans = swarm_plans.write().await;
        let Some(plan) = plans.get_mut(&swarm_id) else {
            return;
        };
        previous_items = plan.items.clone();
        let now_ms = now_unix_ms();
        let mut changed = false;
        for item in plan.items.iter_mut().filter(|item| {
            item.assigned_to.as_deref() == Some(req_session_id)
                && matches!(item.status.as_str(), "queued" | "running" | "running_stale")
        }) {
            item.status = new_status.to_string();
            let progress = plan.task_progress.entry(item.id.clone()).or_default();
            progress.last_checkpoint_unix_ms = Some(now_ms);
            progress.checkpoint_summary = Some(format!("task {new_status} via report"));
            progress.completed_at_unix_ms = Some(now_ms);
            progress.stale_since_unix_ms = None;
            changed = true;
        }
        if !changed {
            return;
        }
        plan.version += 1;
    }
    let swarm_state = SwarmState {
        members: Arc::clone(swarm_members),
        swarms_by_id: Arc::clone(swarms_by_id),
        plans: Arc::clone(swarm_plans),
        coordinators: Arc::clone(swarm_coordinators),
    };
    persist_swarm_state_for(&swarm_id, &swarm_state).await;
    broadcast_swarm_plan_with_previous(
        &swarm_id,
        Some("task_reported".to_string()),
        Some(&previous_items),
        swarm_plans,
        swarm_members,
        swarms_by_id,
    )
    .await;
}

// Purpose: Validate and commit a task assignment, notify participants and start eligible server-side work.
// Invariants: Coalesce concurrent mutations, reject blocked or freshly claimed work and leave attached clients in charge of their turns.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/comm_control/dispatch.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/assignment_targets.rs
// ├── crates/jcode-app-core/src/server/comm_control.rs
// ├── crates/jcode-app-core/src/server/comm_control_assigned.rs
// ├── crates/jcode-app-core/src/server/debug.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/swarm.rs
// ├── crates/jcode-app-core/src/server/swarm_event_history.rs
// ├── crates/jcode-app-core/src/server/swarm_mutation_state.rs
// ├── crates/jcode-app-core/src/server/swarm_status.rs
// ├── crates/jcode-app-core/src/server/swarm_text.rs
// ├── crates/jcode-app-core/src/server/swarm_todo_link.rs
// ├── crates/jcode-plan/src/lib.rs
// ├── crates/jcode-plan/src/model.rs
// ├── crates/jcode-protocol/src/notifications.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/comm_control/dispatch.rs
// ├── crates/jcode-app-core/src/server/comm_control.rs
// ├── crates/jcode-app-core/src/server/comm_control/assign.rs
// ├── crates/jcode-app-core/src/server/comm_control/handoff.rs
// └── crates/jcode-app-core/src/server/comm_control/task_control.rs
use super::*;
use crate::server::state::send_event_to_targets;

/// How an assign_task request interacts with the durable mutation dedup layer.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum AssignDedupMode {
    /// Direct client requests: an identical request within the final-state
    /// TTL replays the persisted response instead of re-dispatching. This
    /// absorbs client-side retries of the same logical request.
    ReplayFinal,
    /// Task-control-driven dispatches (retry/reassign/replace/salvage): each
    /// invocation is a deliberate new attempt, so a persisted success from a
    /// previous identical attempt must not swallow the re-dispatch (a worker
    /// failing within the TTL would otherwise make the coordinator's retry a
    /// silent no-op). Concurrent in-flight duplicates still coalesce.
    AlwaysDispatch,
}

#[expect(
    clippy::too_many_arguments,
    reason = "task assignment coordinates sessions, interrupts, connections, swarm plan state, and event history"
)]
pub(super) async fn handle_comm_assign_task_with_mode(
    id: u64,
    req_session_id: String,
    target_session: Option<String>,
    task_id: Option<String>,
    message: Option<String>,
    dedup_mode: AssignDedupMode,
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
    let requested_target_session = target_session.and_then(|target| {
        let trimmed = target.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_string())
    });
    let requested_task_id = task_id.and_then(|task_id| {
        let trimmed = task_id.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_string())
    });

    let swarm_id = match require_plan_driver_swarm(
        id,
        &req_session_id,
        "Only the coordinator can assign tasks.",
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

    let mutation_key = swarm_mutation_request_key(
        &req_session_id,
        "assign_task",
        &[
            swarm_id.clone(),
            requested_target_session
                .clone()
                .unwrap_or_else(|| "__next_available__".to_string()),
            requested_task_id
                .clone()
                .unwrap_or_else(|| "__next_runnable__".to_string()),
            message.as_deref().unwrap_or("").to_owned(),
        ],
    );
    let mutation_state = match dedup_mode {
        AssignDedupMode::ReplayFinal => {
            begin_swarm_mutation_or_replay(
                swarm_mutation_runtime,
                &mutation_key,
                "assign_task",
                &req_session_id,
                id,
                client_event_tx,
            )
            .await
        }
        AssignDedupMode::AlwaysDispatch => {
            begin_swarm_mutation_no_replay(
                swarm_mutation_runtime,
                &mutation_key,
                "assign_task",
                &req_session_id,
                id,
                client_event_tx,
            )
            .await
        }
    };
    let Some(mutation_state) = mutation_state else {
        return;
    };

    let target_session = match resolve_assignment_target_session(
        &req_session_id,
        &swarm_id,
        requested_target_session.as_deref(),
        swarm_members,
        swarm_plans,
    )
    .await
    {
        Ok(target_session) => target_session,
        Err(message) => {
            finish_swarm_mutation_request(
                swarm_mutation_runtime,
                &mutation_state,
                PersistedSwarmMutationResponse::Error {
                    message,
                    retry_after_secs: None,
                },
            )
            .await;
            return;
        }
    };

    let (selected_task_id, task_content, participant_ids, plan_item_count, blocked_reason) = {
        let now_ms = now_unix_ms();
        let mut plans = swarm_plans.write().await;
        let plan = plans
            .entry(swarm_id.clone())
            .or_insert_with(VersionedPlan::new);
        let selected_task_id = requested_task_id
            .clone()
            .or_else(|| next_unassigned_runnable_item_id(plan));
        // Double-assignment guard: a direct assign_task naming an item that is
        // already assigned and actively worked is a coordination bug (observed
        // live: run_plan dispatched a node, then an explicit assign_task
        // silently re-assigned it to a second worker and both edited the same
        // files for minutes). Deliberate re-dispatch goes through task_control
        // (retry/reassign/replace/salvage), which uses AlwaysDispatch and is
        // exempt. Auto-selection only picks unassigned items, so only an
        // explicit task_id can conflict.
        let conflict_reason = if dedup_mode == AssignDedupMode::ReplayFinal {
            requested_task_id.as_deref().and_then(|task_id| {
                plan.items
                    .iter()
                    .find(|item| item.id == task_id)
                    .and_then(|item| {
                        active_assignment_conflict(
                            &item.status,
                            item.assigned_to.as_deref(),
                            plan.task_progress.get(task_id),
                            now_ms,
                            swarm_task_stale_after().as_millis() as u64,
                        )
                    })
                    .map(|conflict| active_assignment_error(task_id, &conflict))
            })
        } else {
            None
        };
        let blocked_reason = conflict_reason.or_else(|| {
            requested_task_id
                .as_deref()
                .and_then(|task_id| explicit_task_blocked_reason(plan, task_id))
        });
        let found_idx = if blocked_reason.is_some() {
            None
        } else {
            selected_task_id.as_ref().and_then(|selected_task_id| {
                plan.items
                    .iter()
                    .position(|item| item.id == *selected_task_id)
            })
        };
        if let Some(found_idx) = found_idx {
            let item_id = plan.items[found_idx].id.clone();
            let content = plan.items[found_idx].content.clone();

            // Index resolved under this same plan lock, so it stays valid.
            let item = &mut plan.items[found_idx];
            item.assigned_to = Some(target_session.clone());
            item.status = "queued".to_string();
            plan.task_progress.insert(
                item_id.clone(),
                SwarmTaskProgress {
                    assigned_session_id: Some(target_session.clone()),
                    assignment_summary: Some(truncate_detail(
                        &combine_assignment_text(&content, message.as_deref()),
                        120,
                    )),
                    assigned_at_unix_ms: Some(now_ms),
                    ..SwarmTaskProgress::default()
                },
            );
            plan.version += 1;
            plan.participants.insert(req_session_id.clone());
            plan.participants.insert(target_session.clone());
            (
                Some(item_id.clone()),
                Some(content),
                plan.participants.clone(),
                plan.items.len(),
                None,
            )
        } else {
            (None, None, HashSet::new(), 0, blocked_reason)
        }
    };

    // The plan write above either recorded the assignment (from here
    // `assignment_loads` marks the target busy) or abandoned it (no runnable
    // task / blocked), so an auto-picked target's in-flight claim is released
    // in both cases. Explicit targets never claimed; `assign_next` releases
    // its own pre-claimed pick after this handler returns.
    if requested_target_session.is_none() {
        release_auto_assign_claim(&swarm_id, &target_session);
    }

    let Some(selected_task_id) = selected_task_id else {
        let message = blocked_reason.unwrap_or_else(|| {
            requested_task_id.as_ref().map_or_else(
                || "No runnable unassigned tasks are available in the swarm plan".to_string(),
                |task_id| format!("Task '{}' not found in swarm plan", task_id),
            )
        });
        finish_swarm_mutation_request(
            swarm_mutation_runtime,
            &mutation_state,
            PersistedSwarmMutationResponse::Error {
                message,
                retry_after_secs: None,
            },
        )
        .await;
        return;
    };
    let Some(content) = task_content else {
        finish_swarm_mutation_request(
            swarm_mutation_runtime,
            &mutation_state,
            PersistedSwarmMutationResponse::Error {
                message: format!(
                    "Task '{}' could not be assigned because its content was unavailable.",
                    selected_task_id
                ),
                retry_after_secs: None,
            },
        )
        .await;
        return;
    };

    let swarm_state = SwarmState {
        members: Arc::clone(swarm_members),
        swarms_by_id: Arc::clone(swarms_by_id),
        plans: Arc::clone(swarm_plans),
        coordinators: Arc::clone(swarm_coordinators),
    };
    persist_swarm_state_for(&swarm_id, &swarm_state).await;
    // Mirror the assignment onto the requesting coordinator's matching todo so
    // the pinned todo band shows this worker's emoji on that row.
    crate::server::swarm_todo_link::link_assignment(
        &req_session_id,
        &selected_task_id,
        &content,
        &target_session,
    );

    broadcast_swarm_plan(
        &swarm_id,
        Some("task_assigned".to_string()),
        swarm_plans,
        swarm_members,
        swarms_by_id,
    )
    .await;
    record_swarm_event(
        event_history,
        event_counter,
        swarm_event_tx,
        req_session_id.clone(),
        None,
        Some(swarm_id.clone()),
        SwarmEventType::PlanUpdate {
            swarm_id: swarm_id.clone(),
            item_count: plan_item_count,
        },
    )
    .await;

    let coordinator_name = {
        let members = swarm_members.read().await;
        members
            .get(&req_session_id)
            .and_then(|member| member.friendly_name.clone())
    };
    let brief = crate::server::swarm_todo_link::assignment_brief(
        &req_session_id,
        &selected_task_id,
        &content,
    );
    let mut notification = if let Some(ref extra) = message {
        format!(
            "Task assigned to you by coordinator: {} — {}",
            content, extra
        )
    } else {
        format!("Task assigned to you by coordinator: {}", content)
    };
    if let Some(brief) = brief.as_deref() {
        notification.push_str("\n\n");
        notification.push_str(brief);
    }
    let assignment_text = combine_assignment_text(&content, message.as_deref());
    set_member_task_label(&target_session, &assignment_text, swarm_members).await;
    update_member_status(
        &target_session,
        "queued",
        Some(truncate_detail(&assignment_text, 120)),
        swarm_members,
        swarms_by_id,
        Some(event_history),
        Some(event_counter),
        Some(swarm_event_tx),
    )
    .await;

    let target_agent = task_agent_session(&target_session, sessions, swarm_members).await;
    let target_has_client = {
        let connections = client_connections.read().await;
        connections
            .values()
            .any(|connection| connection.session_id == target_session)
    };
    if target_has_client {
        crate::server::background_tasks::deliver_wake_message(
            &target_session,
            notification.clone(),
            "task_assigned",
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
            |_| true,
        )
        .await;
    } else {
        // The run spawned below reads this at its first step.
        queue_soft_interrupt_for_session(
            &target_session,
            notification.clone(),
            false,
            SoftInterruptSource::System,
            soft_interrupt_queues,
            sessions,
        )
        .await;
    }
    if let Some(member) = swarm_members.read().await.get(&target_session) {
        send_event_to_targets(
            [&member.event_tx],
            ServerEvent::Notification {
                from_session: req_session_id.clone(),
                from_name: coordinator_name.clone(),
                notification_type: NotificationType::Message {
                    scope: Some("dm".to_string()),
                    channel: None,
                    tldr: None,
                },
                message: notification,
            },
        );
    }

    if !target_has_client && let Some(agent_arc) = target_agent {
        let target_session_for_run = target_session.clone();
        let swarm_members_for_run = Arc::clone(swarm_members);
        let swarms_for_run = Arc::clone(swarms_by_id);
        let swarm_plans_for_run = Arc::clone(swarm_plans);
        let swarm_coordinators_for_run = Arc::clone(swarm_coordinators);
        let swarm_id_for_run = swarm_id.clone();
        let task_id_for_run = selected_task_id.clone();
        let event_history_for_run = Arc::clone(event_history);
        let event_counter_for_run = Arc::clone(event_counter);
        let swarm_event_tx_for_run = swarm_event_tx.clone();
        spawn_assigned_task_run(
            agent_arc,
            target_session_for_run,
            swarm_id_for_run,
            task_id_for_run,
            assignment_text,
            swarm_members_for_run,
            swarms_for_run,
            swarm_plans_for_run,
            swarm_coordinators_for_run,
            event_history_for_run,
            event_counter_for_run,
            swarm_event_tx_for_run,
        );
    }

    let plan_msg = format!(
        "Plan updated: task '{}' assigned to {}.",
        selected_task_id, target_session
    );
    let members = swarm_members.read().await;
    for sid in participant_ids {
        if sid == target_session || sid == req_session_id {
            continue;
        }
        if let Some(member) = members.get(&sid) {
            send_event_to_targets(
                [&member.event_tx],
                ServerEvent::Notification {
                    from_session: req_session_id.clone(),
                    from_name: coordinator_name.clone(),
                    notification_type: NotificationType::Message {
                        scope: Some("plan".to_string()),
                        channel: None,
                        tldr: None,
                    },
                    message: plan_msg.clone(),
                },
            );
        }
    }

    finish_swarm_mutation_request(
        swarm_mutation_runtime,
        &mutation_state,
        PersistedSwarmMutationResponse::AssignTask {
            task_id: selected_task_id,
            target_session,
        },
    )
    .await;
}

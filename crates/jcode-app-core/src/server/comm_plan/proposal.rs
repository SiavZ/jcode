// Purpose: Validate dependencies before applying a coordinator update or storing a worker proposal for review.
// Invariants: Reject cycles before mutation and release member guards before queuing interrupts.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/comm_plan/proposal.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/swarm.rs
// ├── crates/jcode-app-core/src/server/swarm_event_history.rs
// ├── crates/jcode-app-core/src/server/swarm_mutation_state.rs
// ├── crates/jcode-plan/src/graph.rs
// ├── crates/jcode-plan/src/model.rs
// ├── crates/jcode-protocol/src/notifications.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-swarm-core/src/lib.rs
// ├── crates/jcode-todo-policy/src/stages/layout.rs
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/comm_plan/proposal.rs
// ├── crates/jcode-app-core/src/server/comm_plan.rs
// └── crates/jcode-app-core/src/server/comm_plan_tests.rs
use super::*;
use crate::server::state::send_event_to_targets;

/// Reject plans whose dependency graph contains a cycle. Cyclic items can never
/// become runnable (`summarize_plan_graph` parks them in `blocked_ids` forever),
/// so letting one into a live plan silently wedges all dependent work. Returns
/// a user-facing error naming the
/// cyclic item ids, or `None` when the graph is a valid DAG.
pub(super) fn plan_cycle_error(items: &[PlanItem]) -> Option<String> {
    let cycle_ids = crate::plan::cycle_item_ids(items);
    if cycle_ids.is_empty() {
        return None;
    }
    Some(format!(
        "Plan rejected: dependency cycle among item(s): {}. Fix the blocked_by \
         edges so the plan forms a DAG, then propose again.",
        cycle_ids.join(", ")
    ))
}

#[expect(
    clippy::too_many_arguments,
    reason = "plan proposal updates sessions, swarm coordination, shared context, interrupts, and event history"
)]
pub(in crate::server) async fn handle_comm_propose_plan(
    id: u64,
    req_session_id: String,
    items: Vec<PlanItem>,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
    swarms_by_id: &Arc<RwLock<HashMap<String, HashSet<String>>>>,
    shared_context: &Arc<RwLock<HashMap<String, HashMap<String, SharedContext>>>>,
    swarm_plans: &Arc<RwLock<HashMap<String, VersionedPlan>>>,
    swarm_coordinators: &Arc<RwLock<HashMap<String, String>>>,
    sessions: &SessionAgents,
    soft_interrupt_queues: &SessionInterruptQueues,
    event_history: &Arc<RwLock<std::collections::VecDeque<SwarmEvent>>>,
    event_counter: &Arc<std::sync::atomic::AtomicU64>,
    swarm_event_tx: &broadcast::Sender<SwarmEvent>,
    _swarm_mutation_runtime: &SwarmMutationRuntime,
) {
    let swarm_id = {
        let members = swarm_members.read().await;
        members
            .get(&req_session_id)
            .and_then(|member| member.swarm_id.clone())
    };

    let swarm_id = match swarm_id.as_ref() {
        Some(swarm_id) => swarm_id.clone(),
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

    let (from_name, coordinator_id) = {
        let members = swarm_members.read().await;
        let from_name = members
            .get(&req_session_id)
            .and_then(|member| member.friendly_name.clone());
        let coordinators = swarm_coordinators.read().await;
        let coordinator_id = coordinators.get(&swarm_id).cloned();
        (from_name, coordinator_id)
    };
    let from_label = from_name
        .clone()
        .unwrap_or_else(|| req_session_id.chars().take(8).collect());

    let Some(coordinator_id) = coordinator_id else {
        send_event_to_targets(
            [client_event_tx],
            ServerEvent::Error {
                id,
                message: "No coordinator for this swarm.".to_string(),
                retry_after_secs: None,
                server_resumes: false,
            },
        );
        return;
    };

    if coordinator_id == req_session_id {
        // Close the last entry path for dependency cycles into live plans: the
        // dag seed/expand ops validate acyclicity, but this direct-update path
        // used to write `plan.items` verbatim. A cyclic task can never become
        // runnable (it lands in blocked_ids forever), silently wedging all
        // dependent work, so reject for light plans too, matching `dag::seed`
        // which rejects cycles in both modes.
        if let Some(message) = plan_cycle_error(&items) {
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
        let (version, participant_ids) = {
            let mut plans = swarm_plans.write().await;
            let plan = plans
                .entry(swarm_id.clone())
                .or_insert_with(VersionedPlan::new);
            plan.participants.insert(req_session_id.clone());
            // A lane plan is re-derived from the todo list on every launch;
            // keep the status and owner of lanes already in flight so the plan
            // mirrors the todos without forgetting running work.
            let mut items = items.clone();
            if !items.is_empty()
                && items
                    .iter()
                    .all(|item| item.id.starts_with(crate::todo::stages::LANE_ID_PREFIX))
            {
                for item in &mut items {
                    if let Some(previous) = plan.items.iter().find(|p| p.id == item.id) {
                        item.status = previous.status.clone();
                        item.assigned_to = previous.assigned_to.clone();
                    }
                }
            }
            for item in &items {
                if let Some(owner) = &item.assigned_to {
                    plan.participants.insert(owner.clone());
                }
            }
            plan.replace_items(items.clone());
            plan.version += 1;
            (plan.version, plan.participants.clone())
        };

        let notification_msg = format!(
            "Plan updated by {} ({} items, v{})",
            from_label,
            items.len(),
            version
        );
        let recipients: Vec<String> = participant_ids
            .into_iter()
            .filter(|sid| *sid != req_session_id)
            .collect();
        // Never hold swarm_members across the awaits below: persist and
        // broadcast re-read it, and a queued writer between the two reads
        // deadlocks the server (tokio RwLock is fair).
        {
            let members = swarm_members.read().await;
            for sid in &recipients {
                if let Some(member) = members.get(sid) {
                    send_event_to_targets(
                        [&member.event_tx],
                        ServerEvent::Notification {
                            from_session: req_session_id.clone(),
                            from_name: from_name.clone(),
                            notification_type: NotificationType::Message {
                                scope: Some("plan".to_string()),
                                channel: None,
                                tldr: None,
                            },
                            message: notification_msg.clone(),
                        },
                    );
                }
            }
        }
        for sid in recipients {
            queue_soft_interrupt_for_session(
                &sid,
                notification_msg.clone(),
                false,
                SoftInterruptSource::System,
                soft_interrupt_queues,
                sessions,
            )
            .await;
        }

        let swarm_state = SwarmState {
            members: Arc::clone(swarm_members),
            swarms_by_id: Arc::clone(swarms_by_id),
            plans: Arc::clone(swarm_plans),
            coordinators: Arc::clone(swarm_coordinators),
        };
        persist_swarm_state_for(&swarm_id, &swarm_state).await;

        broadcast_swarm_plan(
            &swarm_id,
            Some("coordinator_direct_update".to_string()),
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
            from_name.clone(),
            Some(swarm_id.clone()),
            SwarmEventType::PlanUpdate {
                swarm_id: swarm_id.clone(),
                item_count: items.len(),
            },
        )
        .await;

        send_event_to_targets([client_event_tx], ServerEvent::Done { id });
        return;
    }

    // Non-coordinator proposal path. A cycle among the proposed items alone is
    // a cycle in any merged graph, so reject it here for immediate proposer
    // feedback instead of storing a proposal that can only bounce at approval.
    // (Cycles that only form against the *existing* plan are caught at
    // approve-time, where the merge is authoritative.)
    if let Some(message) = plan_cycle_error(&items) {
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

    let proposal_key = format!("plan_proposal:{req_session_id}");
    let proposal_value = serde_json::to_string(&items).unwrap_or_else(|_| "[]".to_string());
    {
        let mut context = shared_context.write().await;
        let swarm_context = context.entry(swarm_id.clone()).or_insert_with(HashMap::new);
        let now = Instant::now();
        swarm_context.insert(
            proposal_key.clone(),
            SharedContext {
                key: proposal_key.clone(),
                value: proposal_value,
                from_session: req_session_id.clone(),
                from_name: from_name.clone(),
                created_at: now,
                updated_at: now,
            },
        );
    }
    record_swarm_event(
        event_history,
        event_counter,
        swarm_event_tx,
        req_session_id.clone(),
        from_name.clone(),
        Some(swarm_id.clone()),
        SwarmEventType::PlanProposal {
            swarm_id: swarm_id.clone(),
            proposer_session: req_session_id.clone(),
            item_count: items.len(),
        },
    )
    .await;

    let summary = summarize_plan_items(&items, 3);
    let notification_msg = format!(
        "Plan proposal from {} ({} items). Summary: {}. Review with communicate read key '{}'.",
        from_label,
        items.len(),
        summary,
        proposal_key
    );

    let proposer_confirmation = "Plan proposal sent to coordinator (not yet applied).".to_string();
    {
        let members = swarm_members.read().await;
        if let Some(member) = members.get(&coordinator_id) {
            send_event_to_targets(
                [&member.event_tx],
                ServerEvent::Notification {
                    from_session: req_session_id.clone(),
                    from_name: from_name.clone(),
                    notification_type: NotificationType::Message {
                        scope: Some("plan_proposal".to_string()),
                        channel: None,
                        tldr: None,
                    },
                    message: notification_msg.clone(),
                },
            );
            send_event_to_targets(
                [&member.event_tx],
                ServerEvent::SwarmPlanProposal {
                    swarm_id: swarm_id.clone(),
                    proposer_session: req_session_id.clone(),
                    proposer_name: from_name.clone(),
                    items: items.clone(),
                    summary: summary.clone(),
                    proposal_key: proposal_key.clone(),
                },
            );
        }
        if let Some(member) = members.get(&req_session_id) {
            send_event_to_targets(
                [&member.event_tx],
                ServerEvent::Notification {
                    from_session: req_session_id.clone(),
                    from_name: from_name.clone(),
                    notification_type: NotificationType::Message {
                        scope: Some("plan_proposal".to_string()),
                        channel: None,
                        tldr: None,
                    },
                    message: proposer_confirmation.clone(),
                },
            );
        }
    }
    crate::server::background_tasks::deliver_wake_message(
        &coordinator_id,
        notification_msg.clone(),
        "plan_proposed",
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
    queue_soft_interrupt_for_session(
        &req_session_id,
        proposer_confirmation,
        false,
        SoftInterruptSource::System,
        soft_interrupt_queues,
        sessions,
    )
    .await;

    send_event_to_targets([client_event_tx], ServerEvent::Done { id });
}

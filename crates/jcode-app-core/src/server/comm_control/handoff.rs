// Purpose: Validate reassign, replace and salvage requests and forward available progress to the replacement worker.
// Invariants: Reject unsafe transfers and notify the displaced worker only after the plan confirms the new owner.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/comm_control/handoff.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/agent/turn_history.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/comm_control.rs
// ├── crates/jcode-app-core/src/server/comm_control/dispatch.rs
// ├── crates/jcode-app-core/src/server/debug.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/swarm_mutation_state.rs
// ├── crates/jcode-app-core/src/server/swarm_text.rs
// ├── crates/jcode-plan/src/lib.rs
// ├── crates/jcode-plan/src/model.rs
// ├── crates/jcode-protocol/src/notifications.rs
// ├── crates/jcode-protocol/src/swarm_status.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/comm_control/handoff.rs
// ├── crates/jcode-app-core/src/server/comm_control.rs
// └── crates/jcode-app-core/src/server/comm_control/task_control.rs
use super::*;
use crate::server::state::send_event_to_targets;

fn format_salvage_message(
    source_session: &str,
    source_name: Option<&str>,
    summaries: &[crate::protocol::ToolCallSummary],
    extra_message: Option<&str>,
) -> String {
    let label = source_name.unwrap_or(source_session);
    let mut output = format!(
        "Salvage prior progress from {}. Review this before continuing the task.\n\n",
        label
    );
    if summaries.is_empty() {
        output.push_str("No recorded tool call summary was available from the previous assignee.");
    } else {
        output.push_str("Recent prior activity:\n");
        for call in summaries.iter().take(12) {
            let result = if call.brief_output.trim().is_empty() {
                "no result summary"
            } else {
                call.brief_output.as_str()
            };
            output.push_str(&format!(
                "- {}: {}\n",
                call.tool_name,
                truncate_detail(result, 180)
            ));
        }
    }
    if let Some(extra) = extra_message {
        output.push_str("\n\nAdditional coordinator instructions:\n");
        output.push_str(extra);
    }
    output
}

#[expect(
    clippy::too_many_arguments,
    reason = "transfer forwards the validated task and dispatch resources"
)]
pub(super) async fn transfer_assignment(
    id: u64,
    req_session_id: String,
    action: TaskControlAction,
    swarm_id: String,
    snapshot: TaskSnapshot,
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
    let Some(assignee) = snapshot.assigned_to else {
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
    let Some(new_target) = target_session else {
        send_event_to_targets(
            [client_event_tx],
            ServerEvent::Error {
                id,
                message: format!("'target_session' is required for {}.", action.as_str()),
                retry_after_secs: None,
                server_resumes: false,
            },
        );
        return;
    };

    if new_target == assignee {
        send_event_to_targets(
            [client_event_tx],
            ServerEvent::Error {
                id,
                message: format!("Task '{}' is already assigned to '{}'.", task_id, assignee),
                retry_after_secs: None,
                server_resumes: false,
            },
        );
        return;
    }

    if snapshot.status == "running" {
        send_event_to_targets(
            [client_event_tx],
            ServerEvent::Error {
                id,
                message: format!(
                    "Task '{}' is actively running on '{}'. Wait, wake, or stop that agent before handing the task off.",
                    task_id, assignee
                ),
                retry_after_secs: Some(1),
                server_resumes: false,
            },
        );
        return;
    }

    if action == TaskControlAction::Replace
        && !matches!(
            snapshot.status.as_str(),
            "queued" | "failed" | "stopped" | "crashed" | "running_stale"
        )
    {
        send_event_to_targets(
            [client_event_tx],
            ServerEvent::Error {
                id,
                message: format!(
                    "Task '{}' is '{}' and cannot be safely replaced.",
                    task_id, snapshot.status
                ),
                retry_after_secs: None,
                server_resumes: false,
            },
        );
        return;
    }

    let forwarded_message = if action == TaskControlAction::Salvage {
        let prior_name = active_swarm_member(&assignee, swarm_members)
            .await
            .and_then(|member| member.friendly_name);
        let summaries =
            if let Some(agent_arc) = task_agent_session(&assignee, sessions, swarm_members).await {
                if let Ok(agent) = agent_arc.try_lock() {
                    agent.get_tool_call_summaries(12)
                } else {
                    vec![]
                }
            } else {
                vec![]
            };
        let mut salvage = format_salvage_message(
            &assignee,
            prior_name.as_deref(),
            &summaries,
            message.as_deref(),
        );
        if let Some(progress) = snapshot.progress.as_ref() {
            if let Some(summary) = progress.checkpoint_summary.as_deref() {
                salvage.push_str("\n\nLatest checkpoint summary:\n");
                salvage.push_str(summary);
            }
            if let Some(detail) = progress.last_detail.as_deref() {
                salvage.push_str("\n\nLatest recorded detail:\n");
                salvage.push_str(detail);
            }
        }
        Some(salvage)
    } else if action == TaskControlAction::Replace {
        Some(message.as_ref().map_or_else(
        || format!("This task is replacing prior assignee '{}'.", assignee),
        |extra| format!(
            "This task is replacing prior assignee '{}'.\n\nAdditional coordinator instructions:\n{}",
            assignee, extra
        ),
    ))
    } else {
        message
    };

    let displaced_task_id = task_id.clone();
    let displaced_new_target = new_target.clone();
    let displaced_req_session = req_session_id.clone();
    handle_comm_assign_task_with_mode(
        id,
        req_session_id,
        Some(new_target),
        Some(task_id),
        forwarded_message,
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

    // Tell the displaced worker to stand down, but only when the
    // takeover actually landed (the re-dispatch above can still fail,
    // e.g. on an unknown target session, and then the prior assignee
    // keeps the task). Without this the displaced worker keeps
    // editing the same files as its replacement until a human DMs it.
    let takeover_landed = {
        let swarm_plans = swarm_plans.read().await;
        swarm_plans
            .get(&swarm_id)
            .and_then(|plan| plan.items.iter().find(|item| item.id == displaced_task_id))
            .is_some_and(|item| item.assigned_to.as_deref() == Some(displaced_new_target.as_str()))
    };
    if takeover_landed {
        let stand_down = format!(
            "Task '{}' has been handed off to '{}' by the coordinator ({}). Stop working \
         on it immediately: do not make further edits or commits for that task. If \
         you have uncommitted progress worth keeping, note it in a brief message to \
         the coordinator, then stand down.",
            displaced_task_id,
            displaced_new_target,
            action.as_str()
        );
        queue_soft_interrupt_for_session(
            &assignee,
            stand_down.clone(),
            true,
            SoftInterruptSource::System,
            soft_interrupt_queues,
            sessions,
        )
        .await;
        if let Some(member) = swarm_members.read().await.get(&assignee) {
            send_event_to_targets(
                [&member.event_tx],
                ServerEvent::Notification {
                    from_session: displaced_req_session,
                    from_name: None,
                    notification_type: NotificationType::Message {
                        scope: Some("dm".to_string()),
                        channel: None,
                        tldr: None,
                    },
                    message: stand_down,
                },
            );
        }
    }
}

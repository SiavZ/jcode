// Purpose: Review stored worker proposals, merge approved items and publish the coordinator’s decision.
// Invariants: Authorize the coordinator, validate merged size and acyclicity and retain invalid proposals for correction.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/comm_plan.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/comm_plan/proposal.rs
// ├── crates/jcode-app-core/src/server/comm_plan_tests.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/swarm.rs
// ├── crates/jcode-app-core/src/server/swarm_event_history.rs
// ├── crates/jcode-app-core/src/server/swarm_mutation_state.rs
// ├── crates/jcode-plan/src/model.rs
// ├── crates/jcode-protocol/src/notifications.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-swarm-core/src/lib.rs
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/comm_plan.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_swarm_work.rs
// ├── crates/jcode-app-core/src/server/client_lightweight_control.rs
// ├── crates/jcode-app-core/src/server/comm_plan_tests.rs
// └── crates/jcode-app-core/src/server/lightweight_work.rs
use super::swarm_mutation_state::{
    PersistedSwarmMutationResponse, SwarmMutationRuntime, begin_or_replay, finish_request,
    request_key,
};
use super::{
    SessionInterruptQueues, SharedContext, SwarmEvent, SwarmEventType, SwarmMember, SwarmState,
    VersionedPlan, broadcast_swarm_plan, persist_swarm_state_for, queue_soft_interrupt_for_session,
    record_swarm_event, summarize_plan_items,
};
use crate::plan::PlanItem;
use crate::protocol::{NotificationType, ServerEvent};
use jcode_agent_runtime::SoftInterruptSource;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::{RwLock, broadcast, mpsc};

use super::SessionAgents;

mod proposal;
pub(super) use proposal::handle_comm_propose_plan;
use proposal::plan_cycle_error;

#[expect(
    clippy::too_many_arguments,
    reason = "plan approval updates sessions, swarm coordination, interrupts, and event history"
)]
pub(super) async fn handle_comm_approve_plan(
    id: u64,
    req_session_id: String,
    proposer_session: String,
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
    swarm_mutation_runtime: &SwarmMutationRuntime,
) {
    let swarm_id = match require_coordinator_swarm(
        id,
        &req_session_id,
        "Only the coordinator can approve plan proposals.",
        client_event_tx,
        swarm_members,
        swarm_coordinators,
    )
    .await
    {
        Some(swarm_id) => swarm_id,
        None => return,
    };

    let mutation_key = request_key(
        &req_session_id,
        "approve_plan",
        &[swarm_id.clone(), proposer_session.clone()],
    );
    let Some(mutation_state) = begin_or_replay(
        swarm_mutation_runtime,
        &mutation_key,
        "approve_plan",
        &req_session_id,
        id,
        client_event_tx,
    )
    .await
    else {
        return;
    };

    let proposal_key = format!("plan_proposal:{proposer_session}");
    let proposal_value = {
        let context = shared_context.read().await;
        context
            .get(&swarm_id)
            .and_then(|swarm_context| swarm_context.get(&proposal_key))
            .map(|context| context.value.clone())
    };

    let proposal = match proposal_value {
        Some(proposal) => proposal,
        None => {
            finish_request(
                swarm_mutation_runtime,
                &mutation_state,
                PersistedSwarmMutationResponse::Error {
                    message: format!("No pending plan proposal from session '{proposer_session}'"),
                    retry_after_secs: None,
                },
            )
            .await;
            return;
        }
    };

    if let Ok(items) = serde_json::from_str::<Vec<PlanItem>>(&proposal) {
        let existing_count = swarm_plans
            .read()
            .await
            .get(&swarm_id)
            .map(|plan| plan.items.len())
            .unwrap_or_default();
        let merged_count = existing_count.saturating_add(items.len());
        if merged_count > jcode_plan::MAX_PLAN_ITEMS {
            finish_request(
                swarm_mutation_runtime,
                &mutation_state,
                PersistedSwarmMutationResponse::Error {
                    message: format!(
                        "Plan approval would contain {merged_count} items, exceeding the per-swarm limit of {}; finish or clear stale plan nodes first.",
                        jcode_plan::MAX_PLAN_ITEMS
                    ),
                    retry_after_secs: None,
                },
            )
            .await;
            return;
        }
        // Validate the merged graph (existing plan + proposed items) for
        // dependency cycles before committing. A cycle here permanently wedges
        // every task that depends on it, so reject the approval and keep the
        // proposal pending for the proposer to fix and re-propose.
        let merged_cycle_error = {
            let plans = swarm_plans.read().await;
            let mut merged: Vec<PlanItem> = plans
                .get(&swarm_id)
                .map(|plan| plan.items.clone())
                .unwrap_or_default();
            merged.extend(items.iter().cloned());
            plan_cycle_error(&merged)
        };
        if let Some(message) = merged_cycle_error {
            finish_request(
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

        let participant_ids = {
            let mut plans = swarm_plans.write().await;
            let plan = plans
                .entry(swarm_id.clone())
                .or_insert_with(VersionedPlan::new);
            plan.items.extend(items.clone());
            plan.version += 1;
            plan.participants.insert(req_session_id.clone());
            plan.participants.insert(proposer_session.clone());
            for item in &items {
                if let Some(owner) = &item.assigned_to {
                    plan.participants.insert(owner.clone());
                }
            }
            plan.participants.clone()
        };

        {
            let mut context = shared_context.write().await;
            if let Some(swarm_context) = context.get_mut(&swarm_id) {
                swarm_context.remove(&proposal_key);
            }
        }

        broadcast_swarm_plan(
            &swarm_id,
            Some("proposal_approved".to_string()),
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
                item_count: items.len(),
            },
        )
        .await;

        let coordinator_name = {
            let members = swarm_members.read().await;
            members
                .get(&req_session_id)
                .and_then(|member| member.friendly_name.clone())
        };

        let message = format!(
            "Plan approved by coordinator: {} items added from {}",
            items.len(),
            proposer_session
        );
        // Release swarm_members before queueing interrupts and persisting
        // (persist re-reads it); see the coordinator direct-update path.
        let mut recipients = Vec::new();
        {
            let members = swarm_members.read().await;
            for sid in participant_ids {
                if let Some(member) = members.get(&sid) {
                    let _ = member.event_tx.send(ServerEvent::Notification {
                        from_session: req_session_id.clone(),
                        from_name: coordinator_name.clone(),
                        notification_type: NotificationType::Message {
                            scope: Some("plan".to_string()),
                            channel: None,
                            tldr: None,
                        },
                        message: message.clone(),
                    });
                    recipients.push(sid);
                }
            }
        }
        for sid in recipients {
            let _ = queue_soft_interrupt_for_session(
                &sid,
                message.clone(),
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
    }

    finish_request(
        swarm_mutation_runtime,
        &mutation_state,
        PersistedSwarmMutationResponse::Done,
    )
    .await;
}

#[expect(
    clippy::too_many_arguments,
    reason = "plan rejection updates sessions, swarm coordination, interrupts, and event history"
)]
pub(super) async fn handle_comm_reject_plan(
    id: u64,
    req_session_id: String,
    proposer_session: String,
    reason: Option<String>,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
    shared_context: &Arc<RwLock<HashMap<String, HashMap<String, SharedContext>>>>,
    swarm_coordinators: &Arc<RwLock<HashMap<String, String>>>,
    sessions: &SessionAgents,
    soft_interrupt_queues: &SessionInterruptQueues,
    swarms_by_id: &Arc<RwLock<HashMap<String, HashSet<String>>>>,
    event_history: &Arc<RwLock<std::collections::VecDeque<SwarmEvent>>>,
    event_counter: &Arc<std::sync::atomic::AtomicU64>,
    swarm_event_tx: &broadcast::Sender<SwarmEvent>,
    swarm_mutation_runtime: &SwarmMutationRuntime,
) {
    let swarm_id = match require_coordinator_swarm(
        id,
        &req_session_id,
        "Only the coordinator can reject plan proposals.",
        client_event_tx,
        swarm_members,
        swarm_coordinators,
    )
    .await
    {
        Some(swarm_id) => swarm_id,
        None => return,
    };

    let mutation_key = request_key(
        &req_session_id,
        "reject_plan",
        &[
            swarm_id.clone(),
            proposer_session.clone(),
            reason.clone().unwrap_or_default(),
        ],
    );
    let Some(mutation_state) = begin_or_replay(
        swarm_mutation_runtime,
        &mutation_key,
        "reject_plan",
        &req_session_id,
        id,
        client_event_tx,
    )
    .await
    else {
        return;
    };

    let proposal_key = format!("plan_proposal:{proposer_session}");
    let proposal_exists = {
        let context = shared_context.read().await;
        context
            .get(&swarm_id)
            .and_then(|swarm_context| swarm_context.get(&proposal_key))
            .is_some()
    };

    if !proposal_exists {
        finish_request(
            swarm_mutation_runtime,
            &mutation_state,
            PersistedSwarmMutationResponse::Error {
                message: format!("No pending plan proposal from session '{proposer_session}'"),
                retry_after_secs: None,
            },
        )
        .await;
        return;
    }

    {
        let mut context = shared_context.write().await;
        if let Some(swarm_context) = context.get_mut(&swarm_id) {
            swarm_context.remove(&proposal_key);
        }
    }

    let coordinator_name = {
        let members = swarm_members.read().await;
        members
            .get(&req_session_id)
            .and_then(|member| member.friendly_name.clone())
    };

    let proposer_tx = swarm_members
        .read()
        .await
        .get(&proposer_session)
        .map(|member| member.event_tx.clone());
    if let Some(proposer_tx) = proposer_tx {
        let reason_msg = reason
            .as_ref()
            .map(|reason| format!(": {reason}"))
            .unwrap_or_default();
        let message = format!("Your plan proposal was rejected by the coordinator{reason_msg}");
        let _ = proposer_tx.send(ServerEvent::Notification {
            from_session: req_session_id.clone(),
            from_name: coordinator_name.clone(),
            notification_type: NotificationType::Message {
                scope: Some("dm".to_string()),
                channel: None,
                tldr: None,
            },
            message: message.clone(),
        });

        super::background_tasks::deliver_wake_message(
            &proposer_session,
            message,
            "plan_rejected",
            SoftInterruptSource::PeerMessage,
            sessions,
            soft_interrupt_queues,
            super::live_turn::LiveTurnSwarmContext::new(
                swarm_members,
                swarms_by_id,
                event_history,
                event_counter,
                swarm_event_tx,
            ),
            |_| true,
        )
        .await;
    }
    record_swarm_event(
        event_history,
        event_counter,
        swarm_event_tx,
        req_session_id.clone(),
        coordinator_name,
        Some(swarm_id.clone()),
        SwarmEventType::Notification {
            notification_type: "plan_rejected".to_string(),
            message: proposer_session.clone(),
        },
    )
    .await;

    finish_request(
        swarm_mutation_runtime,
        &mutation_state,
        PersistedSwarmMutationResponse::Done,
    )
    .await;
}

#[cfg(test)]
#[path = "comm_plan_tests.rs"]
mod tests;

async fn require_coordinator_swarm(
    id: u64,
    req_session_id: &str,
    permission_error: &str,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
    swarm_coordinators: &Arc<RwLock<HashMap<String, String>>>,
) -> Option<String> {
    let (swarm_id, is_coordinator) = {
        let members = swarm_members.read().await;
        let swarm_id = members
            .get(req_session_id)
            .and_then(|member| member.swarm_id.clone());
        let is_coordinator = if let Some(ref swarm_id) = swarm_id {
            let coordinators = swarm_coordinators.read().await;
            coordinators
                .get(swarm_id)
                .map(|coordinator| coordinator == req_session_id)
                .unwrap_or(false)
        } else {
            false
        };
        (swarm_id, is_coordinator)
    };

    if !is_coordinator {
        let _ = client_event_tx.send(ServerEvent::Error {
            id,
            message: permission_error.to_string(),
            retry_after_secs: None,
            server_resumes: false,
        });
        return None;
    }

    match swarm_id {
        Some(swarm_id) => Some(swarm_id),
        None => {
            let _ = client_event_tx.send(ServerEvent::Error {
                id,
                message: "Not in a swarm.".to_string(),
                retry_after_secs: None,
                server_resumes: false,
            });
            None
        }
    }
}

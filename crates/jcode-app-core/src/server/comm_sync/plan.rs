// Purpose: Summarize the requester’s plan or reattach a session to its participants and broadcast the current version.
// Invariants: Reject requests outside a swarm, persist participation before broadcasting and acknowledge only an existing plan on resync.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/comm_sync/plan.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/swarm.rs
// ├── crates/jcode-app-core/src/server/swarm_event_history.rs
// ├── crates/jcode-plan/src/model.rs
// ├── crates/jcode-protocol/src/notifications.rs
// ├── crates/jcode-protocol/src/plan_status.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/comm_sync/plan.rs
// └── crates/jcode-app-core/src/server/comm_sync.rs
use crate::protocol::{NotificationType, PlanGraphStatus, ServerEvent};
use crate::server::state::send_event_to_targets;
use crate::server::{
    SwarmEvent, SwarmEventType, SwarmMember, SwarmState, VersionedPlan, broadcast_swarm_plan,
    persist_swarm_state_for, record_swarm_event,
};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use tokio::sync::{RwLock, broadcast, mpsc};

pub(in crate::server) struct CommResyncPlanContext<'a> {
    pub(in crate::server) client_event_tx: &'a mpsc::UnboundedSender<ServerEvent>,
    pub(in crate::server) swarm_members: &'a Arc<RwLock<HashMap<String, SwarmMember>>>,
    pub(in crate::server) swarms_by_id: &'a Arc<RwLock<HashMap<String, HashSet<String>>>>,
    pub(in crate::server) swarm_plans: &'a Arc<RwLock<HashMap<String, VersionedPlan>>>,
    pub(in crate::server) swarm_coordinators: &'a Arc<RwLock<HashMap<String, String>>>,
    pub(in crate::server) event_history: &'a Arc<RwLock<std::collections::VecDeque<SwarmEvent>>>,
    pub(in crate::server) event_counter: &'a Arc<std::sync::atomic::AtomicU64>,
    pub(in crate::server) swarm_event_tx: &'a broadcast::Sender<SwarmEvent>,
}

pub(in crate::server) async fn handle_comm_plan_status(
    id: u64,
    req_session_id: String,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
    swarm_plans: &Arc<RwLock<HashMap<String, VersionedPlan>>>,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
) {
    let swarm_id = {
        let members = swarm_members.read().await;
        members
            .get(&req_session_id)
            .and_then(|member| member.swarm_id.clone())
    };

    let Some(swarm_id) = swarm_id else {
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
    };

    let summary = {
        let plans = swarm_plans.read().await;
        let plan = plans.get(&swarm_id);
        if let Some(plan) = plan {
            PlanGraphStatus::from_versioned_plan(swarm_id.clone(), plan, Some(8), Vec::new())
        } else {
            PlanGraphStatus::empty_for_swarm(swarm_id.clone())
        }
    };

    send_event_to_targets(
        [client_event_tx],
        ServerEvent::CommPlanStatusResponse { id, summary },
    );
}

pub(in crate::server) async fn handle_comm_resync_plan(
    id: u64,
    req_session_id: String,
    ctx: &CommResyncPlanContext<'_>,
) {
    let swarm_id = {
        let members = ctx.swarm_members.read().await;
        members
            .get(&req_session_id)
            .and_then(|member| member.swarm_id.clone())
    };

    if let Some(swarm_id) = swarm_id {
        let plan_state = {
            let mut plans = ctx.swarm_plans.write().await;
            plans.get_mut(&swarm_id).map(|plan| {
                plan.participants.insert(req_session_id.clone());
                (plan.version, plan.items.len())
            })
        };
        if let Some((version, item_count)) = plan_state {
            let swarm_state = SwarmState {
                members: Arc::clone(ctx.swarm_members),
                swarms_by_id: Arc::clone(ctx.swarms_by_id),
                plans: Arc::clone(ctx.swarm_plans),
                coordinators: Arc::clone(ctx.swarm_coordinators),
            };
            persist_swarm_state_for(&swarm_id, &swarm_state).await;
            if let Some(member) = ctx.swarm_members.read().await.get(&req_session_id) {
                send_event_to_targets(
                    [&member.event_tx],
                    ServerEvent::Notification {
                        from_session: req_session_id.clone(),
                        from_name: member.friendly_name.clone(),
                        notification_type: NotificationType::Message {
                            scope: Some("plan".to_string()),
                            channel: None,
                            tldr: None,
                        },
                        message: format!(
                            "Plan attached to this session (v{}, {} items).",
                            version, item_count
                        ),
                    },
                );
            }
            broadcast_swarm_plan(
                &swarm_id,
                Some("resync".to_string()),
                ctx.swarm_plans,
                ctx.swarm_members,
                ctx.swarms_by_id,
            )
            .await;
            record_swarm_event(
                ctx.event_history,
                ctx.event_counter,
                ctx.swarm_event_tx,
                req_session_id.clone(),
                None,
                Some(swarm_id.clone()),
                SwarmEventType::PlanUpdate {
                    swarm_id: swarm_id.clone(),
                    item_count,
                },
            )
            .await;
            send_event_to_targets([ctx.client_event_tx], ServerEvent::Done { id });
        } else {
            send_event_to_targets(
                [ctx.client_event_tx],
                ServerEvent::Error {
                    id,
                    message: "No swarm plan exists for this swarm.".to_string(),
                    retry_after_secs: None,
                    server_resumes: false,
                },
            );
        }
    } else {
        send_event_to_targets(
            [ctx.client_event_tx],
            ServerEvent::Error {
                id,
                message: "Not in a swarm.".to_string(),
                retry_after_secs: None,
                server_resumes: false,
            },
        );
    }
}

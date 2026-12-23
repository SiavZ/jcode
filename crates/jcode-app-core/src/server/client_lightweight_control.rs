// Purpose: Handle upgrade, ping and spawn requests and sequence one-shot dispatch and output draining.
// Invariants: Keep ping outside mutation admission, scope comm reservations by session and process auth changes after a failed acknowledgement.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_lightweight_control.rs
// ├── crates/jcode-app-core/src/server/await_members_state.rs
// ├── crates/jcode-app-core/src/server/client_actions.rs
// ├── crates/jcode-app-core/src/server/client_comm.rs
// ├── crates/jcode-app-core/src/server/client_comm_swarms.rs
// ├── crates/jcode-app-core/src/server/client_notify.rs
// ├── crates/jcode-app-core/src/server/client_writer.rs
// ├── crates/jcode-app-core/src/server/comm_await.rs
// ├── crates/jcode-app-core/src/server/comm_control.rs
// ├── crates/jcode-app-core/src/server/comm_plan.rs
// ├── crates/jcode-app-core/src/server/comm_report_durability_tests.rs
// ├── crates/jcode-app-core/src/server/comm_session.rs
// ├── crates/jcode-app-core/src/server/comm_sync.rs
// ├── crates/jcode-app-core/src/server/debug.rs
// ├── crates/jcode-app-core/src/server/file_touch_service.rs
// ├── crates/jcode-app-core/src/server/lightweight_member.rs
// ├── crates/jcode-app-core/src/server/lightweight_member_tests.rs
// ├── crates/jcode-app-core/src/server/lightweight_messaging.rs
// ├── crates/jcode-app-core/src/server/lightweight_work.rs
// ├── crates/jcode-app-core/src/server/runtime_upgrade.rs
// ├── crates/jcode-app-core/src/server/session_connections.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/swarm_mutation_state.rs
// ├── crates/jcode-app-core/src/server/swarm_status.rs
// ├── crates/jcode-app-core/src/server/swarm_text.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/runtime_activity.rs
// ├── crates/jcode-base/src/transport/mod.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── crates/jcode-swarm-core/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/client_lightweight_control.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_startup.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_swarm.rs
// └── crates/jcode-app-core/src/server/client_lifecycle_swarm_work.rs
use super::client_actions::{
    NotifySessionContext, handle_applet_action, handle_close_applet, handle_notify_session,
};
use super::client_comm::{
    handle_comm_channel_members, handle_comm_list, handle_comm_list_channels, handle_comm_message,
    handle_comm_read, handle_comm_share, handle_comm_subscribe_channel,
    handle_comm_unsubscribe_channel,
};
use super::client_comm_swarms::{handle_comm_list_swarms, handle_comm_set_swarm_label};
use super::client_writer::write_direct_event;
use super::comm_await::{CommAwaitMembersContext, handle_comm_await_members};
use super::comm_control::{
    handle_comm_assign_next, handle_comm_assign_role, handle_comm_assign_task,
    handle_comm_task_control,
};
use super::comm_plan::{
    handle_comm_approve_plan, handle_comm_propose_plan, handle_comm_reject_plan,
};
use super::comm_session::{handle_comm_list_models, handle_comm_spawn, handle_comm_stop};
use super::comm_sync::{
    CommResyncPlanContext, handle_comm_plan_status, handle_comm_read_context,
    handle_comm_resync_plan, handle_comm_status, handle_comm_summary,
};
use super::{
    AwaitMembersRuntime, ChannelSubscriptions, ClientConnectionInfo, FileTouchService,
    SessionAgents, SessionInterruptQueues, SharedContext, SwarmEvent, SwarmMember,
    SwarmMutationRuntime, VersionedPlan, format_structured_completion_report, truncate_detail,
    update_member_status_with_report_tldr,
};
use crate::config::SwarmSpawnMode;
use crate::protocol::{Request, ServerEvent};
use crate::provider::Provider;
use anyhow::Result;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::{Mutex, RwLock, broadcast, mpsc};

pub(super) fn parse_swarm_spawn_mode(
    id: u64,
    spawn_mode: Option<String>,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
) -> Option<Option<SwarmSpawnMode>> {
    match spawn_mode {
        Some(value) => match SwarmSpawnMode::parse(&value) {
            Some(mode) => Some(Some(mode)),
            None => {
                let _ = client_event_tx.send(ServerEvent::Error {
                    id,
                    message: format!(
                        "Invalid spawn_mode '{value}'. Expected one of: visible, headless, inline, auto"
                    ),
                    retry_after_secs: None,
                    server_resumes: false,
                });
                None
            }
        },
        None => Some(None),
    }
}

#[path = "lightweight_member.rs"]
mod member;
use member::ensure_lightweight_swarm_member;

#[path = "lightweight_messaging.rs"]
mod messaging;

#[path = "lightweight_work.rs"]
mod work;
pub(super) use member::persist_reported_member_swarm;
/// Extract the session_id from a Comm* request that carries one, so the
/// lightweight control path can ensure swarm membership before dispatching.
/// Returns None for requests that do not reference a swarm session.
fn comm_request_session_id(request: &Request) -> Option<&str> {
    match request {
        Request::CommShare { session_id, .. }
        | Request::CommRead { session_id, .. }
        | Request::CommMessage {
            from_session: session_id,
            ..
        }
        | Request::CommList { session_id, .. }
        | Request::CommListChannels { session_id, .. }
        | Request::CommListSwarms { session_id, .. }
        | Request::CommSetSwarmLabel { session_id, .. }
        | Request::CommChannelMembers { session_id, .. }
        | Request::CommProposePlan { session_id, .. }
        | Request::CommApprovePlan { session_id, .. }
        | Request::CommRejectPlan { session_id, .. }
        | Request::CommSpawn { session_id, .. }
        | Request::CommListModels { session_id, .. }
        | Request::CommStop { session_id, .. }
        | Request::CommAssignRole { session_id, .. }
        | Request::CommSummary { session_id, .. }
        | Request::CommStatus { session_id, .. }
        | Request::CommReport { session_id, .. }
        | Request::CommPlanStatus { session_id, .. }
        | Request::CommReadContext { session_id, .. }
        | Request::CommResyncPlan { session_id, .. }
        | Request::CommAssignTask { session_id, .. }
        | Request::CommAssignNext { session_id, .. }
        | Request::CommTaskControl { session_id, .. }
        | Request::CommSubscribeChannel { session_id, .. }
        | Request::CommUnsubscribeChannel { session_id, .. }
        | Request::CommAwaitMembers { session_id, .. } => Some(session_id),
        _ => None,
    }
}
pub(super) use member::LightweightControlContext;
pub(super) async fn handle_lightweight_control_request(
    request: Request,
    writer: Arc<Mutex<crate::transport::WriteHalf>>,
    context: LightweightControlContext<'_>,
) -> Result<()> {
    let LightweightControlContext {
        sessions,
        global_session_id,
        provider_template,
        swarm_members,
        swarms_by_id,
        swarm_plans,
        swarm_coordinators,
        channel_subscriptions,
        channel_subscriptions_by_session,
        client_connections,
        event_history,
        event_counter,
        swarm_event_tx,
        mcp_pool,
        soft_interrupt_queues,
        swarm_mutation_runtime,
        ..
    } = context;
    if let Request::UpgradeRuntime { id, ref candidate } = request {
        return super::runtime_upgrade::handle(id, candidate, &writer, sessions).await;
    }
    // Ping only snapshots connection presence. Reserving mutation admission here
    // races the next group-transfer RPC even after the caller receives Pong.
    // It must also remain available while a transfer owns exclusive admission.
    if let Request::Ping { id } = request {
        let event = super::session_connections::connection_presence_pong(
            id,
            client_connections,
            swarm_members,
        )
        .await;
        write_direct_event(&writer, &event).await?;
        return Ok(());
    }

    // Comm requests name their owning session. Scope admission to it so a
    // long-lived request (await_members can hold for an hour) only blocks
    // transfers of that session, not every /cloud move on the runtime.
    let gate = crate::runtime_activity::global();
    let _request_activity = match comm_request_session_id(&request) {
        Some(session) if !session.trim().is_empty() => gate.try_enter_session(session)?,
        _ => gate.try_enter()?,
    };
    let ack = write_direct_event(&writer, &ServerEvent::Ack { id: request.id() }).await;
    // A fire-and-forget auth notice (SDK login flow) may hang up right after
    // writing. The credential change must still be applied.
    if !matches!(request, Request::NotifyAuthChanged { .. }) {
        ack?;
    }

    let (client_event_tx, mut client_event_rx) = mpsc::unbounded_channel::<ServerEvent>();
    let writer_clone = Arc::clone(&writer);
    let event_handle = tokio::spawn(async move {
        while let Some(event) = client_event_rx.recv().await {
            if let Err(error) = write_direct_event(&writer_clone, &event).await {
                // Routine on client reload/disconnect; avoid dumping the full
                // event (an await response can embed whole completion reports).
                let event_desc = crate::logging::truncate_for_log(&format!("{:?}", event), 200);
                crate::logging::warn(&format!(
                    "lightweight control writer failed while sending {}: {}",
                    event_desc, error
                ));
                break;
            }
        }
    });

    // Auto-register the session referenced by a Comm* request as a swarm
    // member. Headless `jcode run` agents are in-process and never Subscribe,
    // so their session_id has no SwarmMember entry on the server and every
    // swarm action fails with "Not in a swarm" (#1748). Registering here makes
    // the swarm tool work for lightweight clients without a Subscribe frame.
    if let Some(session_id) = comm_request_session_id(&request) {
        ensure_lightweight_swarm_member(session_id, sessions, swarm_members, swarms_by_id).await;
    }

    match request {
        Request::CommSpawn {
            id,
            session_id: req_session_id,
            lane_id,
            working_dir,
            initial_message,
            request_nonce,
            spawn_mode,
            model,
            effort,
            label,
            agent,
        } => {
            let spawn_mode = match parse_swarm_spawn_mode(id, spawn_mode, &client_event_tx) {
                Some(spawn_mode) => spawn_mode,
                None => return Ok(()),
            };
            handle_comm_spawn(
                id,
                req_session_id,
                lane_id,
                working_dir,
                initial_message,
                request_nonce,
                spawn_mode,
                model,
                effort,
                label,
                agent,
                &client_event_tx,
                sessions,
                global_session_id,
                provider_template,
                swarm_members,
                swarms_by_id,
                swarm_coordinators,
                swarm_plans,
                channel_subscriptions,
                channel_subscriptions_by_session,
                event_history,
                event_counter,
                swarm_event_tx,
                mcp_pool,
                soft_interrupt_queues,
                swarm_mutation_runtime,
                client_connections,
            )
            .await;
        }
        Request::CommListModels {
            id,
            session_id: req_session_id,
        } => {
            handle_comm_list_models(id, &req_session_id, sessions, provider_template, |event| {
                let _ = client_event_tx.send(event);
            })
            .await;
        }
        other => messaging::dispatch(other, context, &client_event_tx).await,
    }
    drop(client_event_tx);
    let _ = event_handle.await;
    Ok(())
}

#[cfg(test)]
#[path = "comm_report_durability_tests.rs"]
mod comm_report_durability_tests;

#[cfg(test)]
#[path = "lightweight_member_tests.rs"]
mod lightweight_swarm_member_tests;

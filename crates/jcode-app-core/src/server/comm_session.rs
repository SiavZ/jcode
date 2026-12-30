// Purpose: Admit and deduplicate spawn requests, expose worker model routes and route stop operations.
// Invariants: Serialize admission per swarm and use the template catalog if the requester’s agent cannot be locked.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/comm_session.rs
// ├── crates/jcode-app-core/src/agent/provider.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/comm_session/coordination.rs
// ├── crates/jcode-app-core/src/server/comm_session/spawn.rs
// ├── crates/jcode-app-core/src/server/comm_session/visible.rs
// ├── crates/jcode-app-core/src/server/comm_session_agent_def_tests.rs
// ├── crates/jcode-app-core/src/server/comm_session_stop.rs
// ├── crates/jcode-app-core/src/server/comm_session_tests.rs
// ├── crates/jcode-app-core/src/server/comm_spawn_recovery_tests.rs
// ├── crates/jcode-app-core/src/server/debug.rs
// ├── crates/jcode-app-core/src/server/live_turn.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/spawn_admission.rs
// ├── crates/jcode-app-core/src/server/spawn_model_selection.rs
// ├── crates/jcode-app-core/src/server/spawn_policy.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/swarm.rs
// ├── crates/jcode-app-core/src/server/swarm_channels.rs
// ├── crates/jcode-app-core/src/server/swarm_event_history.rs
// ├── crates/jcode-app-core/src/server/swarm_mutation_state.rs
// ├── crates/jcode-app-core/src/server/swarm_spawn_profile.rs
// ├── crates/jcode-app-core/src/server/swarm_stop_target.rs
// ├── crates/jcode-app-core/src/server/swarm_text.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/config/cache.rs
// ├── crates/jcode-base/src/mcp/pool.rs
// ├── crates/jcode-base/src/session/record.rs
// ├── crates/jcode-config-types/src/lib_agents_defaults.rs
// ├── crates/jcode-plan/src/model.rs
// ├── crates/jcode-protocol/src/notifications.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/comm_session.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_swarm_work.rs
// ├── crates/jcode-app-core/src/server/client_lightweight_control.rs
// ├── crates/jcode-app-core/src/server/comm_session_effort_tests.rs
// ├── crates/jcode-app-core/src/server/comm_session_stop.rs
// ├── crates/jcode-app-core/src/server/comm_spawn_recovery_tests.rs
// ├── crates/jcode-app-core/src/server/lane_dispatch.rs
// ├── crates/jcode-app-core/src/server/lightweight_work.rs
// ├── crates/jcode-app-core/src/server/session_transfer_snapshot.rs
// ├── crates/jcode-app-core/src/server/swarm_completion_tests.rs
// └── crates/jcode-tui/src/tui/app/commands_review.rs
use super::ClientConnectionInfo;
use super::swarm_mutation_state::{
    PersistedSwarmMutationResponse, SwarmMutationRuntime, begin_or_replay, finish_request,
    request_key,
};
use super::{
    SessionInterruptQueues, SwarmEvent, SwarmEventType, SwarmMember, SwarmState, VersionedPlan,
    broadcast_swarm_plan, broadcast_swarm_status, fanout_session_event, persist_swarm_state_for,
    record_swarm_event, record_swarm_event_for_session, remove_background_tool_signal,
    remove_session_channel_subscriptions, remove_session_from_swarm,
    remove_session_interrupt_queue, set_member_task_label, truncate_detail,
};
use crate::config::SwarmSpawnMode;
use crate::protocol::{NotificationType, ServerEvent};
use crate::provider::Provider;
use crate::session::Session;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex as StdMutex, OnceLock, Weak};
use std::time::Instant;
use tokio::sync::{Mutex, RwLock, broadcast, mpsc};

use super::SessionAgents;
type ChannelSubscriptions = Arc<RwLock<HashMap<String, HashMap<String, HashSet<String>>>>>;
type ClientConnections = Arc<RwLock<HashMap<String, ClientConnectionInfo>>>;

#[path = "spawn_admission.rs"]
mod spawn_admission;
use spawn_admission::spawn_admission_lock;

#[path = "spawn_model_selection.rs"]
mod spawn_model_selection;
pub(super) use spawn_model_selection::SwarmSpawnSelection;
use spawn_model_selection::{
    provider_key_for_spawn_model, resolve_coordinator_spawn_identity,
    resolve_swarm_spawn_selection, session_swarm_model,
};

/// Local and remote feedback workers share the same explicit model routing.
pub fn apply_feedback_model_override(child: &mut crate::session::Session, model: String) {
    if !is_inherit_sentinel(&model) {
        SwarmSpawnSelection::for_fork(child, Some(model)).apply_to(child);
    }
}

/// Resolve the reasoning effort for a spawned swarm worker (#1165).
///
/// The swarm tool no longer lets agents choose worker effort, so
/// `requested_effort` only arrives from direct protocol clients (SDK). It wins
/// when present, then the user's `agents.swarm_effort` config pin, and
/// then the parent’s effective effort. Without any of these, use low.
#[path = "spawn_policy.rs"]
mod spawn_policy;
use spawn_policy::{inherit_coordinator_selection, resolve_spawn_working_dir};
#[path = "swarm_spawn_profile.rs"]
pub(super) mod swarm_spawn_profile;
pub(super) use spawn_policy::{
    is_inherit_sentinel, resolve_swarm_spawn_effort, resolve_swarm_spawn_mode,
};

mod coordination;
mod spawn;
mod visible;
use coordination::ensure_spawn_coordinator_swarm;
pub(super) use spawn::spawn_swarm_agent;
use visible::{
    persist_headed_startup_message, prepare_visible_spawn_session, register_visible_spawned_member,
    spawn_visible_session_window_with_context,
};

#[cfg(test)]
pub(super) async fn complete_headless_turn(
    session_id: &str,
    publication: &super::swarm::TurnPublication,
    result: anyhow::Result<()>,
    completion_report: Option<String>,
    swarm: &super::live_turn::LiveTurnSwarmContext,
) {
    let (event_tx, mut events) = mpsc::unbounded_channel();
    super::live_turn::complete_live_turn(
        session_id,
        publication,
        result.map_err(|error| (error, None)),
        completion_report,
        crate::protocol::TurnStopReason::Failure,
        &event_tx,
        swarm,
    )
    .await;
    while let Ok(event) = events.try_recv() {
        super::state::fanout_session_event(&swarm.members, session_id, event).await;
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn handle_comm_spawn(
    id: u64,
    req_session_id: String,
    lane_id: Option<String>,
    working_dir: Option<String>,
    initial_message: Option<String>,
    request_nonce: Option<String>,
    spawn_mode: Option<SwarmSpawnMode>,
    model: Option<String>,
    effort: Option<String>,
    label: Option<String>,
    agent: Option<String>,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
    sessions: &SessionAgents,
    global_session_id: &Arc<RwLock<String>>,
    provider_template: &Arc<dyn Provider>,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
    swarms_by_id: &Arc<RwLock<HashMap<String, HashSet<String>>>>,
    swarm_coordinators: &Arc<RwLock<HashMap<String, String>>>,
    swarm_plans: &Arc<RwLock<HashMap<String, VersionedPlan>>>,
    _channel_subscriptions: &ChannelSubscriptions,
    _channel_subscriptions_by_session: &ChannelSubscriptions,
    event_history: &Arc<RwLock<std::collections::VecDeque<SwarmEvent>>>,
    event_counter: &Arc<std::sync::atomic::AtomicU64>,
    swarm_event_tx: &broadcast::Sender<SwarmEvent>,
    mcp_pool: &Arc<crate::mcp::SharedMcpPool>,
    soft_interrupt_queues: &SessionInterruptQueues,
    swarm_mutation_runtime: &SwarmMutationRuntime,
    client_connections: &ClientConnections,
) {
    // Hold this swarm's admission through member registration so concurrent
    // recursive requests cannot all pass the population check against stale
    // state. Unrelated swarms retain independent spawn throughput.
    let admission_key = swarm_members
        .read()
        .await
        .get(&req_session_id)
        .and_then(|member| member.swarm_id.clone())
        .unwrap_or_else(|| req_session_id.clone());
    let admission_lock = spawn_admission_lock(&admission_key);
    let admission_guard = admission_lock.lock().await;
    let swarm_id = match ensure_spawn_coordinator_swarm(
        id,
        &req_session_id,
        client_event_tx,
        swarm_members,
        swarms_by_id,
        swarm_coordinators,
        swarm_plans,
        crate::config::config().agents.swarm_max_concurrent_agents,
    )
    .await
    {
        Some(swarm_id) => swarm_id,
        None => return,
    };

    let mutation_key = request_key(
        &req_session_id,
        "spawn",
        &[
            swarm_id.clone(),
            lane_id.clone().unwrap_or_default(),
            working_dir.clone().unwrap_or_default(),
            initial_message.clone().unwrap_or_default(),
            request_nonce.clone().unwrap_or_default(),
            spawn_mode
                .map(|mode| format!("{mode:?}"))
                .unwrap_or_default(),
            effort.clone().unwrap_or_default(),
            model.clone().unwrap_or_default(),
            label.clone().unwrap_or_default(),
            agent.clone().unwrap_or_default(),
        ],
    );
    let Some(mutation_state) = begin_or_replay(
        swarm_mutation_runtime,
        &mutation_key,
        "spawn",
        &req_session_id,
        id,
        client_event_tx,
    )
    .await
    else {
        return;
    };

    let response = match spawn_swarm_agent(
        &req_session_id,
        &swarm_id,
        lane_id,
        working_dir,
        initial_message,
        spawn_mode,
        model,
        effort,
        label,
        agent,
        sessions,
        global_session_id,
        provider_template,
        swarm_members,
        swarms_by_id,
        swarm_coordinators,
        swarm_plans,
        event_history,
        event_counter,
        swarm_event_tx,
        mcp_pool,
        soft_interrupt_queues,
        client_connections,
    )
    .await
    {
        Ok(new_session_id) => PersistedSwarmMutationResponse::Spawn { new_session_id },
        Err(error) => PersistedSwarmMutationResponse::Error {
            message: format!("Failed to spawn agent: {error}"),
            retry_after_secs: None,
        },
    };

    // The new member is registered (or spawning failed), so the next admission
    // check can safely observe the updated population.
    drop(admission_guard);

    finish_request(swarm_mutation_runtime, &mutation_state, response).await;
}

/// Handle `comm_list_models`: report the model routes available for spawning
/// swarm agents, plus the requester's current model (the spawn default) and
/// any `agents.swarm_model` config pin. Read-only, so it needs no coordinator
/// check or mutation dedup. Uses the requester's live agent catalog when its
/// lock is free, otherwise falls back to the provider template's catalog.
pub(super) async fn handle_comm_list_models(
    id: u64,
    req_session_id: &str,
    sessions: &SessionAgents,
    provider_template: &Arc<dyn Provider>,
    send_event: impl FnOnce(ServerEvent),
) {
    let coordinator = match resolve_coordinator_spawn_identity(req_session_id, sessions).await {
        Ok(identity) => identity,
        Err(error) => {
            crate::logging::warn(&format!("Cannot list coordinator identity: {error}"));
            Default::default()
        }
    };

    let agent = {
        let agent_sessions = sessions.read().await;
        agent_sessions.get(req_session_id).cloned()
    };
    let model_routes = match agent.as_ref().and_then(|agent| agent.try_lock().ok()) {
        Some(agent_guard) => agent_guard.model_routes(),
        // Agent busy (mid-turn, the common case for tool calls) or not
        // resident: the provider template exposes the same route catalog.
        None => provider_template.model_routes(),
    };

    send_event(ServerEvent::CommListModelsResponse {
        id,
        current_model: coordinator.model,
        configured_swarm_model: session_swarm_model(
            req_session_id,
            sessions,
            crate::config::Config::load().agents.swarm_model,
        )
        .await,
        model_routes,
    });
}

#[path = "comm_session_stop.rs"]
mod stop;
pub(super) use stop::handle_comm_stop;

#[path = "swarm_stop_target.rs"]
mod swarm_stop_target;
use swarm_stop_target::*;

#[cfg(test)]
#[path = "comm_session_tests.rs"]
mod comm_session_tests;

#[cfg(test)]
#[path = "comm_spawn_recovery_tests.rs"]
mod comm_spawn_recovery_tests;

#[cfg(test)]
#[path = "comm_session_agent_def_tests.rs"]
mod agent_definition_tests;

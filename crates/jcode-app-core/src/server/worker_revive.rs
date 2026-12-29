// Purpose: Restore missing headless or scheduled agents from persisted sessions under the server reservation.
// Invariants: Use the canonical session manager, reject migration leases and publish interrupt handles before returning an agent.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/worker_revive.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/construction.rs
// ├── crates/jcode-app-core/src/agent/interrupts.rs
// ├── crates/jcode-app-core/src/server/client_state.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/util.rs
// ├── crates/jcode-app-core/src/tool/registry_builtins.rs
// ├── crates/jcode-app-core/src/tool/registry_mcp.rs
// ├── crates/jcode-base/src/config/cache.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/mcp/pool.rs
// ├── crates/jcode-base/src/session/persistence/load.rs
// ├── crates/jcode-base/src/session/record.rs
// ├── crates/jcode-config-types/src/lib_agents_defaults.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── external: anyhow [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/worker_revive.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/comm_control.rs
// ├── crates/jcode-app-core/src/server/headless_recovery_tests/reconnect.rs
// ├── crates/jcode-app-core/src/server/initialization.rs
// └── crates/jcode-app-core/src/server/live_turn/eligibility.rs
//! Lazily restore a headless swarm worker's agent from disk.
//!
//! Startup recovery only restores headless workers that were mid-turn when the
//! server went down. A worker that had already failed (for example on a
//! provider rate limit) or was idle stays in the swarm as a durable member
//! record with no live agent. Every later wake, resume, retry or DM then found
//! "no live agent" and the only way forward was spawning a replacement, which
//! throws away the worker's transcript. This module rebuilds the agent on
//! demand from the persisted session so the coordinator can simply resume it.

use super::{
    SessionAgents, SessionInterruptQueues, SwarmMember, register_background_tool_signal,
    register_session_interrupt_queue,
};
use crate::agent::Agent;
use crate::provider::Provider;
use jcode_agent_runtime::InterruptSignal;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};
use tokio::sync::{Mutex, OnceCell, RwLock};

/// Server-owned handles needed to rebuild an agent. Registered once when the
/// server starts. Tests and embedders that never register it simply get no
/// revival, which preserves the previous behavior.
pub(super) struct WorkerReviveContext {
    pub provider: Arc<dyn Provider>,
    pub sessions: SessionAgents,
    pub mcp_pool: Arc<OnceCell<Arc<crate::mcp::SharedMcpPool>>>,
    pub shutdown_signals: Arc<RwLock<HashMap<String, InterruptSignal>>>,
    pub soft_interrupt_queues: SessionInterruptQueues,
}

static CONTEXT: OnceLock<WorkerReviveContext> = OnceLock::new();

pub(super) fn register_context(context: WorkerReviveContext) {
    let _ = CONTEXT.set(context);
}

/// Return the live agent for `session_id`, restoring it from disk when it is a
/// headless swarm member whose agent is not loaded. Returns `None` when the
/// session is not a headless member, the session file cannot be loaded, or no
/// revive context is registered.
pub(super) async fn live_or_revived_agent(
    session_id: &str,
    sessions: &SessionAgents,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
) -> Option<Arc<Mutex<Agent>>> {
    if let Some(agent) = sessions.read().await.get(session_id).cloned() {
        return Some(agent);
    }
    let is_headless_member = swarm_members
        .read()
        .await
        .get(session_id)
        .is_some_and(|member| member.is_headless);
    if !is_headless_member {
        return None;
    }
    let context = CONTEXT.get()?;
    // A server has one authority. Publishing into two unrelated registries
    // would reintroduce competing owners and split cancellation metadata.
    if !Arc::ptr_eq(sessions, &context.sessions) {
        crate::logging::warn("Refusing worker revival through a non-canonical session manager");
        return None;
    }
    let restored = sessions
        .get_or_start(session_id, || {
            restore_agent(context, session_id, context.provider.fork(), true)
        })
        .await;
    let agent = match restored {
        Ok(agent) => agent,
        Err(error) => {
            crate::logging::warn(&format!(
                "Cannot revive headless worker {session_id}: {error}"
            ));
            return None;
        }
    };
    // A headless member restored from durable state carries a closed
    // placeholder channel. Give it a draining channel so fanout and
    // reachability checks treat it as live again.
    {
        let (event_tx, mut event_rx) =
            tokio::sync::mpsc::unbounded_channel::<crate::protocol::ServerEvent>();
        tokio::spawn(async move { while event_rx.recv().await.is_some() {} });
        if let Some(member) = swarm_members.write().await.get_mut(session_id)
            && member.event_tx.is_closed()
        {
            member.event_tx = event_tx;
        }
    }
    crate::logging::info(&format!(
        "Revived headless swarm worker {session_id} from disk"
    ));
    Some(agent)
}

/// Build a server-owned agent for a persisted session. Headless workers keep
/// their debug visibility and inline tap; other sessions keep their own flags.
pub(super) async fn restore_agent(
    context: &WorkerReviveContext,
    session_id: &str,
    provider: Arc<dyn Provider>,
    headless: bool,
) -> anyhow::Result<Arc<Mutex<Agent>>> {
    let session = crate::server::run_blocking_io(|| crate::session::Session::load(session_id))?;
    // A migrated source or partially received destination must not be revived
    // by a delayed wake. The transfer importer clears the inbound lease only
    // after every selected transcript and swarm snapshot has landed.
    if session.migration_lease_block().is_some() {
        anyhow::bail!("session migration is still in progress");
    }
    let registry = crate::tool::Registry::new(provider.clone()).await;
    if session.is_canary {
        registry.register_selfdev_tools().await;
    }
    let mcp_pool = super::get_shared_mcp_pool(&context.mcp_pool).await;
    registry
        .register_mcp_tools_for_dir(
            None,
            Some(mcp_pool),
            Some("headless".to_string()),
            session.working_dir.as_ref().map(std::path::PathBuf::from),
        )
        .await;
    let mut agent = Agent::try_new_with_session(provider.clone(), registry, session, None)?;
    agent.restore_persisted_soft_interrupts();
    agent.set_debug(headless || agent.is_debug());
    if headless
        && matches!(
            crate::config::config().agents.swarm_spawn_mode,
            crate::config::SwarmSpawnMode::Inline
        )
    {
        agent.set_inline_output_tap(true);
    }
    let agent = Arc::new(Mutex::new(agent));
    super::client_state::register_agent_provider(&agent, provider);

    {
        let guard = agent.lock().await;
        register_session_interrupt_queue(
            &context.soft_interrupt_queues,
            session_id,
            guard.soft_interrupt_queue(),
        )
        .await;
        guard.adopt_late_soft_interrupts();
        context
            .shutdown_signals
            .write()
            .await
            .insert(session_id.to_string(), guard.graceful_shutdown_signal());
        register_background_tool_signal(session_id, guard.background_tool_signal());
    }
    Ok(agent)
}

/// The agent this server owns for `session_id`, restoring it from disk under
/// the session reservation when none is loaded. A scheduled turn that runs on
/// it shares one writer with any client that resumes the session meanwhile.
/// `None`: no server registered in this process.
pub(crate) async fn owned_session_agent(
    session_id: &str,
    provider: &Arc<dyn Provider>,
) -> Option<anyhow::Result<Arc<Mutex<Agent>>>> {
    let context = CONTEXT.get()?;
    Some(
        context
            .sessions
            .get_or_start(session_id, || {
                restore_agent(context, session_id, provider.fork(), false)
            })
            .await,
    )
}

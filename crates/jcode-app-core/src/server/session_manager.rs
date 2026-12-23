// Purpose: Reserve, restore, publish and retire one live agent per session identity.
// Invariants: Serialize creation per target, reject competing owners and keep observers and weak registries aligned with publication.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/last_turn_failure.rs
// ├── crates/jcode-app-core/src/server/session_manager_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_turn_cancel.rs
// ├── crates/jcode-app-core/src/session_env.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/session_manager.rs
// ├── ./crates/jcode-app-core/src/{server.rs} ./crates/jcode-app-core/src/server/account_startup/{capture.rs, pin_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{account_startup_cli_tests.rs, account_startup_control.rs, account_startup_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{background_notification_tests.rs, background_task_event_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{background_tasks.rs, background_wake.rs, background_wake_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_actions.rs, client_actions_part_03_tests.rs, client_actions_resume_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_checkpoint.rs, client_checkpoint_tests.rs, client_comm_context.rs}
// ├── ./crates/jcode-app-core/src/server/{client_comm_message.rs, client_comm_routing_tests.rs, client_comm_target_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_comm_tests.rs, client_disconnect_cleanup.rs}
// ├── ./crates/jcode-app-core/src/server/{client_disconnect_grace_tests.rs, client_interrupt.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_daemon_continuation_socket_tests.rs, client_lifecycle_events.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_part_02_tests.rs, client_lifecycle_part_03_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_part_04_tests.rs, client_lifecycle_part_05_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_socket_tests.rs, client_lifecycle_wake_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lightweight_control.rs, client_notify.rs, client_processing.rs}
// ├── ./crates/jcode-app-core/src/server/{client_response_capability.rs, client_response_capability_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_response_registry_tests.rs, client_resume_all.rs, client_session_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_state_tests.rs, client_subscribe_context.rs, client_target_attach_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_turn_runner.rs, comm_plan_tests.rs, comm_session.rs}
// ├── ./crates/jcode-app-core/src/server/{comm_session_agent_def_tests.rs, comm_session_agent_hook_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{comm_session_agent_policy_tests.rs, comm_session_stop.rs, comm_session_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{comm_sync.rs, comm_sync_summary_tests.rs, debug_command_exec.rs}
// ├── ./crates/jcode-app-core/src/server/{debug_model_choice.rs, debug_server_memory_efficiency_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{debug_server_state.rs, debug_server_state_tests.rs, debug_session_admin.rs}
// ├── ./crates/jcode-app-core/src/server/{debug_swarm_read.rs, file_activity.rs, group_transfer.rs, group_transfer_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{headless.rs, headless_durable_recovery_tests.rs, headless_live_turn_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{headless_recovery.rs, idle_hibernation.rs, initialization.rs, jade_relay.rs}
// ├── ./crates/jcode-app-core/src/server/{lane_dispatch.rs, lifecycle.rs, lightweight_member.rs, lightweight_member_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{live_context_tests.rs, live_wake_tests.rs, mobile_local.rs, mobile_local_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{model_refresh.rs, queue_tests.rs, reload.rs, reload_shutdown.rs}
// ├── ./crates/jcode-app-core/src/server/{reload_shutdown_tests.rs, reload_snapshots.rs, reload_tests.rs, runtime.rs}
// ├── ./crates/jcode-app-core/src/server/{runtime_mcp.rs, runtime_memory_sampling.rs, runtime_upgrade.rs}
// ├── ./crates/jcode-app-core/src/server/{runtime_upgrade_tests.rs, session_accounts_tests.rs, session_end_identity_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{session_lifecycle.rs, session_manager_tests.rs, session_metadata.rs}
// ├── ./crates/jcode-app-core/src/server/{spawn_model_selection.rs, spawn_policy.rs, swarm_owner_tests.rs, swarm_watchdog.rs}
// ├── ./crates/jcode-app-core/src/server/{t3_delivery_tests.rs, tests.rs, usage_limit_resume_tests.rs, worker_reaper.rs}
// ├── ./crates/jcode-app-core/src/server/{worker_revive.rs}
// ├── ./crates/jcode-app-core/src/server/client_lifecycle_tests/{continuations.rs, reattach.rs, sdk_callbacks.rs}
// ├── ./crates/jcode-app-core/src/server/client_lifecycle_tests/{session_metadata.rs, session_services.rs, socket_turns.rs}
// ├── ./crates/jcode-app-core/src/server/client_lifecycle_tests/{system_prompt.rs}
// ├── ./crates/jcode-app-core/src/server/client_session/{attachment.rs, clear.rs, restore.rs, resume.rs, subscribe.rs}
// ├── ./crates/jcode-app-core/src/server/client_session_tests/{clear.rs, concurrency.rs, readiness.rs}
// ├── ./crates/jcode-app-core/src/server/client_session_tests/resume/{attach_without_local_history.rs}
// ├── ./crates/jcode-app-core/src/server/client_session_tests/resume/{busy_existing_attach.rs, different_client_attach.rs}
// ├── ./crates/jcode-app-core/src/server/client_session_tests/resume/{live_events_before_history.rs, multiple_live_attach.rs}
// ├── ./crates/jcode-app-core/src/server/client_session_tests/resume/{reconnect_takeover_with_history.rs}
// ├── ./crates/jcode-app-core/src/server/client_session_tests/resume/{same_client_takeover.rs}
// ├── ./crates/jcode-app-core/src/server/client_state/{history.rs, live_history.rs}
// ├── ./crates/jcode-app-core/src/server/client_state_tests/{history_delta.rs, history_snapshot.rs}
// ├── ./crates/jcode-app-core/src/server/comm_control/{plan_changes.rs}
// ├── ./crates/jcode-app-core/src/server/comm_control_tests/{assign_blocked.rs, assign_busy_skip.rs, assign_double.rs}
// ├── ./crates/jcode-app-core/src/server/comm_control_tests/{assign_less_loaded.rs, assign_next_dependency.rs}
// ├── ./crates/jcode-app-core/src/server/comm_control_tests/{assign_next_metadata.rs, assign_ready_agent.rs, assign_task.rs}
// ├── ./crates/jcode-app-core/src/server/comm_control_tests/{await_explicit_stop.rs, client_attached_dispatch.rs}
// ├── ./crates/jcode-app-core/src/server/comm_control_tests/{retry_and_wake.rs, task_control.rs}
// ├── ./crates/jcode-app-core/src/server/comm_session/{spawn.rs}
// ├── ./crates/jcode-app-core/src/server/comm_session_tests/{model_updates.rs, selection.rs}
// ├── ./crates/jcode-app-core/src/server/debug/{connection.rs}
// ├── ./crates/jcode-app-core/src/server/debug_model_choice/{tests.rs}
// ├── ./crates/jcode-app-core/src/server/debug_server_state/{commands.rs}
// ├── ./crates/jcode-app-core/src/server/debug_swarm_read/{queries.rs}
// ├── ./crates/jcode-app-core/src/server/debug_tests/{debug_execution_tests.rs}
// ├── ./crates/jcode-app-core/src/server/group_transfer/{commands.rs, destination.rs}
// ├── ./crates/jcode-app-core/src/server/headless_durable_recovery_tests/{resume_and_cancel.rs}
// ├── ./crates/jcode-app-core/src/server/jade_relay/{delivery.rs, launcher.rs, listener.rs, startup.rs}
// ├── ./crates/jcode-app-core/src/server/lifecycle/{shutdown.rs} ./crates/jcode-app-core/src/server/live_turn/{eligibility.rs}
// ├── ./crates/jcode-app-core/src/server/live_turn/{wake.rs}
// ├── ./crates/jcode-app-core/src/server/provider_control/{deferred_operations.rs}
// ├── ./crates/jcode-app-core/src/server/provider_control_tests/{account_invalidation.rs, account_switch.rs}
// ├── ./crates/jcode-app-core/src/server/provider_control_tests/{auth_selection.rs, broadcast.rs, provider_hints.rs}
// ├── ./crates/jcode-app-core/src/server/provider_control_tests/{refresh_order.rs, route_selection.rs}
// └── ./crates/jcode-app-core/src/server/state/{interrupts.rs} ./crates/jcode-app-core/src/server/swarm/{restart_notice.rs}
//! The server's single publication authority for live session runtimes.
//!
//! Callers can inspect the registry, but cannot mutate its map. A reservation
//! spans lookup, construction/restoration, and publication for one session ID.
//! Every creation path uses the same gate, including headed and headless work.

use crate::agent::Agent;
use anyhow::{Result, bail};
use std::collections::HashMap;
use std::sync::{Arc, Mutex as StdMutex, Weak};
use tokio::sync::{Mutex, OwnedMutexGuard, RwLock, RwLockReadGuard};

type AgentHandle = Arc<Mutex<Agent>>;
type AgentMap = HashMap<String, AgentHandle>;

#[path = "last_turn_failure.rs"]
mod last_turn_failure;
pub(super) use last_turn_failure::FailureCategory;

#[derive(Default)]
pub(crate) struct SessionManager {
    agents: RwLock<AgentMap>,
    reservations: StdMutex<HashMap<String, Weak<Mutex<()>>>>,
    // Removal hides a runtime, but must not grant a second writer while an old
    // client or task still owns a handle. These weak tombstones do not retain
    // idle agents and expire as soon as the last old handle is gone.
    owners: StdMutex<HashMap<String, Weak<Mutex<Agent>>>>,
    observers: StdMutex<HashMap<String, crate::agent::TurnObserver>>,
    registries: StdMutex<HashMap<String, crate::tool::WeakRegistry>>,
    // Idle EOF removes both the Agent and the swarm member. Keep diagnostics
    // separate from their lifetimes, never from the lifetime of this daemon.
    turn_failures: StdMutex<HashMap<String, last_turn_failure::Record>>,
}

#[cfg(test)]
#[path = "session_manager_tests.rs"]
mod tests;

/// F2 can start a fresh daemon before the old one finishes its EOF cleanup.
pub(crate) fn another_daemon_owns_session(session_id: &str) -> bool {
    let Some(dir) = crate::storage::active_pids_dir() else {
        return false;
    };
    let marker = match std::fs::read_to_string(dir.join(session_id)) {
        Ok(marker) => marker,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return false,
        Err(error) => {
            crate::logging::warn(&format!(
                "Could not read active PID for {session_id}: {error}"
            ));
            return false;
        }
    };
    match marker.trim().parse::<u32>() {
        Ok(pid) => pid != std::process::id(),
        Err(error) => {
            crate::logging::warn(&format!("Invalid active PID for {session_id}: {error}"));
            false
        }
    }
}

/// Remove a live server session and its process-presence marker as one
/// lifecycle operation. Server-owned sessions all share the long-running
/// server PID, so leaving the marker behind makes presence UIs count the
/// removed session forever. The caller retains hook identity through closing
/// lifecycle observers and must forget it once those have been dispatched.
pub(crate) async fn remove_session_entry(
    sessions: &super::SessionAgents,
    session_id: &str,
) -> Option<AgentHandle> {
    super::swarm::cancel_session_turn(session_id).await;
    let removed = sessions.remove(session_id).await;
    if removed.is_some() {
        if !another_daemon_owns_session(session_id) {
            crate::storage::unregister_active_pid(session_id);
        }
        crate::session_env::remove_session_env_keeping_hook_identity(session_id);
    }
    removed
}

impl SessionManager {
    pub(super) fn new() -> Self {
        Self::default()
    }

    pub(super) fn turn_observer(&self, session_id: &str) -> Option<crate::agent::TurnObserver> {
        self.observers
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(session_id)
            .cloned()
    }

    pub(super) fn tool_registry(&self, session_id: &str) -> Option<crate::tool::Registry> {
        self.registries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(session_id)
            .and_then(crate::tool::WeakRegistry::upgrade)
    }

    pub(super) async fn read(&self) -> RwLockReadGuard<'_, AgentMap> {
        self.agents.read().await
    }

    pub(super) fn try_read(
        &self,
    ) -> std::result::Result<RwLockReadGuard<'_, AgentMap>, tokio::sync::TryLockError> {
        self.agents.try_read()
    }

    /// Acquire before any connection, registry or agent guard. Cancellation
    /// drops the owned guard, so an abandoned restore cannot strand a slot.
    pub(super) async fn reserve(&self, session_id: &str) -> SessionReservation<'_> {
        let gate = {
            let mut gates = self
                .reservations
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            gates.retain(|_, gate| gate.strong_count() > 0);
            match gates.get(session_id).and_then(Weak::upgrade) {
                Some(gate) => gate,
                None => {
                    let gate = Arc::new(Mutex::new(()));
                    gates.insert(session_id.to_owned(), Arc::downgrade(&gate));
                    gate
                }
            }
        };
        SessionReservation {
            manager: self,
            session_id: session_id.to_owned(),
            _guard: gate.lock_owned().await,
        }
    }

    pub(super) async fn register_new(&self, session_id: String, agent: AgentHandle) -> Result<()> {
        self.reserve(&session_id).await.publish(agent).await
    }

    pub(super) async fn get_or_start<F, Fut>(
        &self,
        session_id: &str,
        start: F,
    ) -> Result<AgentHandle>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = Result<AgentHandle>>,
    {
        let slot = self.reserve(session_id).await;
        if let Some(agent) = slot.existing().await {
            return Ok(agent);
        }
        slot.ensure_vacant()?;
        let agent = start().await?;
        slot.publish(Arc::clone(&agent)).await?;
        Ok(agent)
    }

    pub(super) async fn remove(&self, session_id: &str) -> Option<AgentHandle> {
        let mut agents = self.agents.write().await;
        let removed = agents.remove(session_id);
        if removed.is_some() {
            self.registries
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .remove(session_id);
            self.observers
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .remove(session_id);
        }
        removed
    }

    pub(super) async fn remove_if_same(&self, session_id: &str, expected: &AgentHandle) -> bool {
        let mut agents = self.agents.write().await;
        if agents
            .get(session_id)
            .is_some_and(|agent| Arc::ptr_eq(agent, expected))
        {
            agents.remove(session_id);
            self.registries
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .remove(session_id);
            self.observers
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .remove(session_id);
            true
        } else {
            false
        }
    }

    pub(super) async fn retain(&self, mut keep: impl FnMut(&String, &AgentHandle) -> bool) {
        let mut agents = self.agents.write().await;
        agents.retain(|id, agent| keep(id, agent));
        self.registries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .retain(|id, _| agents.contains_key(id));
        self.observers
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .retain(|id, _| agents.contains_key(id));
    }

    #[cfg(test)]
    pub(super) fn from_agents(agents: AgentMap) -> Self {
        let registries = agents
            .iter()
            .filter_map(|(id, agent)| {
                agent
                    .try_lock()
                    .ok()
                    .map(|owner| (id.clone(), owner.registry_weak()))
            })
            .collect();
        let observers = agents
            .iter()
            .filter_map(|(id, agent)| {
                agent
                    .try_lock()
                    .ok()
                    .map(|owner| (id.clone(), owner.server_turn_observer()))
            })
            .collect();
        let owners = agents
            .iter()
            .map(|(id, agent)| (id.clone(), Arc::downgrade(agent)))
            .collect();
        Self {
            agents: RwLock::new(agents),
            reservations: StdMutex::default(),
            owners: StdMutex::new(owners),
            observers: StdMutex::new(observers),
            registries: StdMutex::new(registries),
            turn_failures: StdMutex::default(),
        }
    }

    #[cfg(test)]
    pub(super) async fn clear_for_test(&self) {
        self.agents.write().await.clear();
        self.owners.lock().unwrap().clear();
        self.observers.lock().unwrap().clear();
        self.registries.lock().unwrap().clear();
        self.turn_failures.lock().unwrap().clear();
    }

    #[cfg(test)]
    pub(super) async fn write_for_test(&self) -> tokio::sync::RwLockWriteGuard<'_, AgentMap> {
        self.agents.write().await
    }
}

/// Only the manager can construct a publication capability. There is no raw
/// write-map accessor in production, and publication never replaces an owner.
pub(super) struct SessionReservation<'a> {
    manager: &'a SessionManager,
    session_id: String,
    _guard: OwnedMutexGuard<()>,
}

impl SessionReservation<'_> {
    /// Taking an Agent by value prevents restoration through a published Arc.
    pub(super) async fn restore_new(
        &self,
        mut owner: Agent,
        working_dir: Option<&str>,
        selfdev: bool,
    ) -> Result<(
        AgentHandle,
        crate::session::SessionStatus,
        bool,
        crate::agent::RuntimeMutationLease,
    )> {
        self.ensure_vacant()?;
        let lease = owner.claim_runtime_mutation()?;
        let previous = super::run_blocking_io(|| {
            owner.restore_session_deferring_save(&self.session_id, working_dir)
        })?;
        if selfdev {
            owner.set_canary("self-dev");
        }
        let is_canary = owner.is_canary();
        Ok((Arc::new(Mutex::new(owner)), previous, is_canary, lease))
    }

    pub(super) async fn refresh_stale(&self, working_dir: Option<&str>) -> Result<()> {
        if let Some(existing) = self.existing().await
            && let Ok(mut owner) = existing.try_lock()
            && owner.session_copy_is_stale()
        {
            let _lease = owner.claim_runtime_mutation()?;
            super::run_blocking_io(|| {
                owner.restore_session_deferring_save(&self.session_id, working_dir)
            })?;
            super::run_blocking_io(|| owner.persist_restored_session());
        }
        Ok(())
    }

    /// Must precede restoration, which itself may persist session state.
    pub(super) fn ensure_vacant(&self) -> Result<()> {
        let mut owners = self
            .manager
            .owners
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        owners.retain(|_, owner| owner.strong_count() > 0);
        if owners
            .get(&self.session_id)
            .and_then(Weak::upgrade)
            .is_some()
        {
            bail!("Session {} still has a runtime owner", self.session_id);
        }
        Ok(())
    }

    pub(super) async fn existing(&self) -> Option<AgentHandle> {
        self.manager
            .agents
            .read()
            .await
            .get(&self.session_id)
            .cloned()
    }

    pub(super) async fn publish(&self, agent: AgentHandle) -> Result<()> {
        self.publish_rekeyed(None, agent).await
    }

    async fn publish_rekeyed(&self, old_id: Option<&str>, agent: AgentHandle) -> Result<()> {
        let (observer, registry) = {
            let owner = agent
                .try_lock()
                .map_err(|_| anyhow::anyhow!("Cannot publish a busy runtime"))?;
            if owner.session_id() != self.session_id {
                bail!(
                    "Runtime identity does not match reserved session {}",
                    self.session_id
                );
            }
            (owner.server_turn_observer(), owner.registry_weak())
        };
        let mut agents = self.manager.agents.write().await;
        let mut owners = self
            .manager
            .owners
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        owners.retain(|_, owner| owner.strong_count() > 0);
        if let Some(owner) = owners.get(&self.session_id).and_then(Weak::upgrade)
            && !Arc::ptr_eq(&owner, &agent)
        {
            bail!("Session {} still has a runtime owner", self.session_id);
        }
        if let Some(owner) = agents.get(&self.session_id)
            && !Arc::ptr_eq(owner, &agent)
        {
            bail!("Session {} already has a runtime owner", self.session_id);
        }
        if let Some((other_id, _)) = agents.iter().find(|(id, owner)| {
            id.as_str() != self.session_id
                && Some(id.as_str()) != old_id
                && Arc::ptr_eq(owner, &agent)
        }) {
            bail!("Runtime is already published as {other_id}; an explicit rekey is required");
        }
        if let Some(old_id) = old_id.filter(|id| *id != self.session_id) {
            if !agents
                .get(old_id)
                .is_some_and(|owner| Arc::ptr_eq(owner, &agent))
            {
                bail!("Cannot rekey session {old_id}: runtime owner changed");
            }
            agents.remove(old_id);
            owners.remove(old_id);
            self.manager
                .registries
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .remove(old_id);
            self.manager
                .observers
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .remove(old_id);
        }
        self.manager
            .registries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(self.session_id.clone(), registry);
        self.manager
            .observers
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(self.session_id.clone(), observer);
        owners.insert(self.session_id.clone(), Arc::downgrade(&agent));
        agents.insert(self.session_id.clone(), agent);
        Ok(())
    }
}

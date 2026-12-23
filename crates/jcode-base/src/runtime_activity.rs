// Purpose: Reserve scoped runtime work and coordinate global or session-specific idle windows.
// Invariants: Acquire before spawning, release during eligible waits and disable admission on inconsistent accounting.
// Outbound module/file tree:
// crates/jcode-base/src/runtime_activity.rs
// ├── crates/jcode-base/src/hooks.rs
// ├── crates/jcode-base/src/runtime_activity/spawning.rs
// ├── crates/jcode-base/src/runtime_activity/tests.rs
// ├── crates/jcode-logging/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/runtime_activity.rs
// ├── crates/jcode-app-core/src/agent/tool_handoff.rs
// ├── crates/jcode-app-core/src/agent/turn_execution/entry.rs
// ├── crates/jcode-app-core/src/agent/turn_loops/driver.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc/driver.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc/tool_round.rs
// ├── crates/jcode-app-core/src/server/account_usage/runtime_reply.rs
// ├── crates/jcode-app-core/src/server/background_tasks.rs
// ├── crates/jcode-app-core/src/server/client_actions.rs
// ├── crates/jcode-app-core/src/server/client_actions_resume_tests.rs
// ├── crates/jcode-app-core/src/server/client_compaction.rs
// ├── crates/jcode-app-core/src/server/client_input_shell.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_admission.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_dispatch.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_runtime.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_startup.rs
// ├── crates/jcode-app-core/src/server/client_lightweight_control.rs
// ├── crates/jcode-app-core/src/server/client_session/restore.rs
// ├── crates/jcode-app-core/src/server/client_session/subscribe.rs
// ├── crates/jcode-app-core/src/server/client_session_mcp.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/reload_signals.rs
// ├── crates/jcode-app-core/src/server/client_turn_runner.rs
// ├── crates/jcode-app-core/src/server/comm_await/watcher.rs
// ├── crates/jcode-app-core/src/server/comm_control_assigned.rs
// ├── crates/jcode-app-core/src/server/comm_session_stop.rs
// ├── crates/jcode-app-core/src/server/debug/connection.rs
// ├── crates/jcode-app-core/src/server/debug_command_exec.rs
// ├── crates/jcode-app-core/src/server/debug_jobs.rs
// ├── crates/jcode-app-core/src/server/debug_tests.rs
// ├── crates/jcode-app-core/src/server/group_transfer/commands.rs
// ├── crates/jcode-app-core/src/server/group_transfer_tests.rs
// ├── crates/jcode-app-core/src/server/group_transfer_tests/admission.rs
// ├── crates/jcode-app-core/src/server/headless.rs
// ├── crates/jcode-app-core/src/server/headless_recovery.rs
// ├── crates/jcode-app-core/src/server/headless_recovery_tests/reconnect.rs
// ├── crates/jcode-app-core/src/server/lifecycle.rs
// ├── crates/jcode-app-core/src/server/lifecycle/shutdown.rs
// ├── crates/jcode-app-core/src/server/lifecycle/tests.rs
// ├── crates/jcode-app-core/src/server/live_turn.rs
// ├── crates/jcode-app-core/src/server/live_turn/execution.rs
// ├── crates/jcode-app-core/src/server/provider_control.rs
// ├── crates/jcode-app-core/src/server/provider_control/auth_change.rs
// ├── crates/jcode-app-core/src/server/provider_control/deferred_operations.rs
// ├── crates/jcode-app-core/src/server/provider_control/settings.rs
// ├── crates/jcode-app-core/src/server/reload.rs
// ├── crates/jcode-app-core/src/server/reload_tests.rs
// ├── crates/jcode-app-core/src/server/runtime_mcp.rs
// ├── crates/jcode-app-core/src/server/runtime_upgrade.rs
// ├── crates/jcode-app-core/src/server/startup_tests.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume/driver.rs
// ├── crates/jcode-app-core/src/tool/bash_tests/client_identity.rs
// ├── crates/jcode-app-core/src/tool/registry_dispatch.rs
// ├── crates/jcode-base/src/background/adoption.rs
// ├── crates/jcode-base/src/background/registration.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/compaction/strategy.rs
// ├── crates/jcode-base/src/compaction/summary_generation.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-base/src/runtime_activity/spawning.rs
// ├── crates/jcode-base/src/runtime_activity/tests.rs
// └── src/cli/commands/run_agent.rs
//! Atomic runtime admission for idle upgrades and scoped session transfers.
//!
//! Unknown ownership is deliberately global. Scoped transfer reservations never
//! queue, and hold their fences until durable ownership has been changed.
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use tokio::sync::{Notify, OwnedRwLockReadGuard, OwnedRwLockWriteGuard, RwLock};

tokio::task_local! {
    static SESSION: String;
    static ADMISSION: RefCell<Option<ActivityReservation>>;
}

#[derive(Default)]
struct ScopedState {
    unhealthy: bool,
    unknown: usize,
    // Call sites of live unscoped reservations, so transfer diagnostics can
    // name the work that blocks every session instead of a bare count.
    unknown_origins: HashMap<&'static std::panic::Location<'static>, usize>,
    active: HashMap<String, usize>,
    fenced: BTreeSet<String>,
}

// A panic while updating accounting makes ownership uncertain. Retain the
// state for cleanup, but never admit work or transfers using uncertain counts.
fn lock_state(state: &Mutex<ScopedState>) -> MutexGuard<'_, ScopedState> {
    match state.lock() {
        Ok(state) => state,
        Err(poisoned) => {
            let mut state = poisoned.into_inner();
            state.unhealthy = true;
            jcode_logging::error(
                "Runtime activity accounting poisoned; admission disabled until restart",
            );
            state
        }
    }
}

#[derive(Default, Clone)]
pub struct ActivityGate {
    runtime: Arc<RwLock<()>>,
    scoped: Arc<Mutex<ScopedState>>,
    changed: Arc<Notify>,
}

pub struct ActivityReservation {
    _runtime: OwnedRwLockReadGuard<()>,
    gate: ActivityGate,
    session: Option<String>,
    origin: &'static std::panic::Location<'static>,
    changed: Arc<Notify>,
}

impl ActivityReservation {
    /// Keep admission and its owner together across a task boundary. Nested
    /// detached callbacks inherit the same owner even after this future ends,
    /// and the requesting client's terminal identity, captured here before
    /// the spawn, because the task runs on that client's behalf.
    pub fn scope<F: std::future::Future>(
        self,
        future: F,
    ) -> impl std::future::Future<Output = F::Output> {
        let session = self.session.clone();
        let future = crate::hooks::inherit_client_terminal_env(
            ADMISSION.scope(RefCell::new(Some(self)), future),
        );
        async move {
            match session {
                Some(session) => SESSION.scope(session, future).await,
                None => future.await,
            }
        }
    }
}

impl Drop for ActivityReservation {
    fn drop(&mut self) {
        let mut state = lock_state(&self.gate.scoped);
        if self.session.is_none()
            && let Some(origin) = state.unknown_origins.get_mut(self.origin)
        {
            *origin = origin.saturating_sub(1);
            if *origin == 0 {
                state.unknown_origins.remove(self.origin);
            }
        }
        let count = match &self.session {
            Some(session) => state.active.get_mut(session),
            None => Some(&mut state.unknown),
        };
        match count.and_then(|count| {
            let remaining = count.checked_sub(1)?;
            *count = remaining;
            Some(remaining)
        }) {
            Some(0) => {
                if let Some(session) = &self.session {
                    state.active.remove(session);
                }
            }
            Some(_) => {}
            None => {
                state.unhealthy = true;
                jcode_logging::error(
                    "Runtime activity reservation missing from accounting; admission disabled until restart",
                );
            }
        }
        drop(state);
        // Wake transfer admission waiting for this work to drain.
        self.changed.notify_waiters();
    }
}

/// A provider reset is idle time, while its logical turn remains reserved.
/// Cancellation leaves the scope idle; a continuation reacquires admission
/// before it can touch the runtime again.
pub async fn wait_without_activity(wait: impl std::future::Future<Output = bool>) -> bool {
    let held = match ADMISSION.try_with(|slot| slot.borrow_mut().take()) {
        Ok(Some(held)) => held,
        _ => return wait.await,
    };
    let gate = held.gate.clone();
    let session = held.session.clone();
    let origin = held.origin;
    drop(held);
    if !wait.await {
        return false;
    }
    let held = gate.enter_owned(session, origin).await;
    ADMISSION.with(|slot| *slot.borrow_mut() = Some(held));
    true
}

pub struct SessionIdleReservation {
    // A scoped transfer must also prevent a whole-runtime upgrade.
    _runtime: OwnedRwLockReadGuard<()>,
    state: Arc<Mutex<ScopedState>>,
    sessions: BTreeSet<String>,
    changed: Arc<Notify>,
}

impl Drop for SessionIdleReservation {
    fn drop(&mut self) {
        let mut state = lock_state(&self.state);
        for session in &self.sessions {
            state.fenced.remove(session);
        }
        self.changed.notify_waiters();
    }
}

// Keep the expected absence case explicit rather than making task-local lookup
// look like a discarded operational error to the swallowed-error guardrail.
#[allow(clippy::manual_ok_err)]
fn current_session() -> Option<String> {
    // No task-local owner is normal outside a scoped reservation. Such work
    // must be counted globally, never assigned an invented session identity.
    match SESSION.try_with(Clone::clone) {
        Ok(session) => Some(session),
        Err(_) => None,
    }
}

impl ActivityGate {
    #[track_caller]
    pub fn try_enter(&self) -> anyhow::Result<ActivityReservation> {
        self.try_enter_owned(current_session())
    }

    /// Use for work whose effects are not limited to the ambient session.
    #[track_caller]
    pub fn try_enter_global(&self) -> anyhow::Result<ActivityReservation> {
        self.try_enter_owned(None)
    }

    #[track_caller]
    pub fn try_enter_session(&self, session: &str) -> anyhow::Result<ActivityReservation> {
        self.try_enter_owned(Some(session.to_owned()))
    }

    #[track_caller]
    fn try_enter_owned(&self, session: Option<String>) -> anyhow::Result<ActivityReservation> {
        let origin = std::panic::Location::caller();
        let runtime = self.runtime.clone().try_read_owned().map_err(|_| {
            anyhow::anyhow!("Runtime is upgrading while idle. Reconnect and retry the request.")
        })?;
        self.reserve(runtime, session, origin)
    }

    fn reserve(
        &self,
        runtime: OwnedRwLockReadGuard<()>,
        session: Option<String>,
        origin: &'static std::panic::Location<'static>,
    ) -> anyhow::Result<ActivityReservation> {
        // Absent ownership must never masquerade as an unrelated session
        // and bypass a transfer fence.
        let session = session.filter(|id| !id.trim().is_empty());
        let mut state = lock_state(&self.scoped);
        anyhow::ensure!(
            !state.unhealthy,
            "Runtime activity accounting unavailable. Restart the runtime."
        );
        anyhow::ensure!(
            session
                .as_ref()
                .map_or(state.fenced.is_empty(), |id| !state.fenced.contains(id)),
            "Session transfer is in progress. Retry the request."
        );
        let count = if let Some(id) = &session {
            state.active.entry(id.clone()).or_default()
        } else {
            &mut state.unknown
        };
        match count.checked_add(1) {
            Some(next) => *count = next,
            None => {
                state.unhealthy = true;
                anyhow::bail!("Runtime activity count overflow. Restart the runtime.");
            }
        }
        if session.is_none() {
            *state.unknown_origins.entry(origin).or_default() += 1;
        }
        Ok(ActivityReservation {
            _runtime: runtime,
            gate: self.clone(),
            session,
            origin,
            changed: self.changed.clone(),
        })
    }

    /// Background APIs cannot reject accepted tasks. Reserve before spawning.
    #[track_caller]
    pub fn enter(&self) -> impl std::future::Future<Output = ActivityReservation> + '_ {
        self.enter_owned(current_session(), std::panic::Location::caller())
    }

    #[track_caller]
    pub fn enter_global(&self) -> impl std::future::Future<Output = ActivityReservation> + '_ {
        self.enter_owned(None, std::panic::Location::caller())
    }

    #[track_caller]
    pub fn enter_session(
        &self,
        session: &str,
    ) -> impl std::future::Future<Output = ActivityReservation> + '_ {
        self.enter_owned(Some(session.to_owned()), std::panic::Location::caller())
    }

    async fn enter_owned(
        &self,
        session: Option<String>,
        origin: &'static std::panic::Location<'static>,
    ) -> ActivityReservation {
        loop {
            // Register before checking the fence so release between check and
            // await cannot lose its wakeup. The runtime lock supplies its own
            // upgrade-release notification without a polling timer.
            let changed = self.changed.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            let runtime = self.runtime.clone().read_owned().await;
            match self.reserve(runtime, session.clone(), origin) {
                Ok(reservation) => return reservation,
                Err(error) => {
                    jcode_logging::debug(&format!("Runtime activity admission waiting: {error}"));
                }
            }
            changed.await;
        }
    }

    pub fn try_idle(&self) -> Option<OwnedRwLockWriteGuard<()>> {
        // Contention is the expected busy signal, not an operational failure.
        match self.runtime.clone().try_write_owned() {
            Ok(runtime) => {
                if lock_state(&self.scoped).unhealthy {
                    None
                } else {
                    Some(runtime)
                }
            }
            Err(_) => None,
        }
    }

    /// Advisory only: the caller already holds one activity reservation.
    /// Never take the runtime write lock for a hint or use this for admission.
    pub fn has_other_activity(&self) -> bool {
        let Ok(state) = self.scoped.try_lock() else {
            return true;
        };
        state.unhealthy
            || !state.fenced.is_empty()
            || state.unknown + state.active.values().sum::<usize>() > 1
    }

    /// Human-readable description of what currently blocks `sessions` from
    /// a scoped transfer. Used for diagnostics only.
    pub fn busy_summary(&self, sessions: &BTreeSet<String>) -> String {
        let state = lock_state(&self.scoped);
        let mut parts = Vec::new();
        if state.unhealthy {
            parts.push("activity accounting unhealthy (restart the daemon)".to_owned());
        }
        if state.unknown != 0 {
            let mut origins: Vec<_> = state
                .unknown_origins
                .iter()
                .map(|(origin, count)| format!("{}:{} x{count}", origin.file(), origin.line()))
                .collect();
            origins.sort();
            if origins.is_empty() {
                parts.push(format!("{} unscoped task(s)", state.unknown));
            } else {
                parts.push(format!(
                    "{} unscoped task(s) from {}",
                    state.unknown,
                    origins.join(", ")
                ));
            }
        }
        let busy: Vec<_> = sessions
            .iter()
            .filter(|id| state.active.contains_key(*id))
            .map(|id| format!("{id} x{}", state.active[id]))
            .collect();
        if !busy.is_empty() {
            parts.push(format!("busy sessions: {}", busy.join(", ")));
        }
        let fenced: Vec<_> = sessions
            .iter()
            .filter(|id| state.fenced.contains(*id))
            .cloned()
            .collect();
        if !fenced.is_empty() {
            parts.push(format!("already fenced: {}", fenced.join(", ")));
        }
        if self.runtime.try_read().is_err() {
            parts.push("runtime upgrade in progress".to_owned());
        }
        if parts.is_empty() {
            "nothing (transient)".to_owned()
        } else {
            parts.join("; ")
        }
    }

    /// Resolves after any reservation or fence is released.
    pub async fn changed(&self) {
        self.changed.notified().await
    }

    pub fn try_idle_sessions(&self, sessions: &BTreeSet<String>) -> Option<SessionIdleReservation> {
        let runtime = match self.runtime.clone().try_read_owned() {
            Ok(runtime) => runtime,
            // A whole-runtime upgrade already owns the gate.
            Err(_) => return None,
        };
        let mut state = lock_state(&self.scoped);
        if state.unhealthy
            || state.unknown != 0
            || sessions
                .iter()
                .any(|id| state.active.contains_key(id) || state.fenced.contains(id))
        {
            return None;
        }
        state.fenced.extend(sessions.iter().cloned());
        Some(SessionIdleReservation {
            _runtime: runtime,
            state: self.scoped.clone(),
            sessions: sessions.clone(),
            changed: self.changed.clone(),
        })
    }
}

pub fn global() -> &'static ActivityGate {
    static GATE: LazyLock<ActivityGate> = LazyLock::new(ActivityGate::default);
    &GATE
}

mod spawning;
pub use spawning::{spawn, spawn_session};

#[cfg(test)]
mod tests;

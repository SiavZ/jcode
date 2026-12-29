// Purpose: Serialize turn acceptance, runtime mutation and publication using scoped reservations.
// Invariants: Keep identities runtime-local and notify waiters only when the held reservation is released.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/turn_ownership.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/agent/open_work.rs
// ├── crates/jcode-app-core/src/agent/turn_ownership/swarm_nudge.rs
// ├── crates/jcode-app-core/src/agent/turn_ownership_tests.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// └── external: uuid [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/agent/turn_ownership.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/interrupts.rs
// ├── crates/jcode-app-core/src/agent/provider/selection.rs
// ├── crates/jcode-app-core/src/agent/session_access.rs
// ├── crates/jcode-app-core/src/agent/startup_accounts.rs
// ├── crates/jcode-app-core/src/agent/turn_execution/entry.rs
// ├── crates/jcode-app-core/src/agent/turn_loops/driver.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc/driver.rs
// ├── crates/jcode-app-core/src/server/comm_control.rs
// ├── crates/jcode-app-core/src/server/comm_control_assigned.rs
// └── crates/jcode-app-core/src/server/comm_control_tests/progress_publication.rs
//! Runtime-local ownership protects acceptance, execution and publication.
mod swarm_nudge;
pub(super) use swarm_nudge::SwarmNudge;

use super::InterruptSignal;
use crate::protocol::TurnIdentity;
use std::sync::{Arc, Mutex as StdMutex, OnceLock};
use tokio::sync::{Mutex, OwnedMutexGuard};

#[derive(Default)]
struct TurnState {
    latest: u64,
    retirement: std::sync::Weak<()>,
    user_choice_revision: u64,
    active: Option<TurnIdentity>,
    /// Resolves once the gate's holder (a turn or a mutation) releases it.
    active_released: Option<tokio::sync::watch::Receiver<()>>,
}

/// Read-only runtime identity snapshot, available while the Agent is locked.
#[derive(Clone)]
pub(crate) struct TurnObserver {
    generation: Arc<str>,
    state: Arc<StdMutex<TurnState>>,
}

impl TurnObserver {
    /// Block new admissions while the prior execution unwinds. The final
    /// handle going away reopens admission, also on a failed retirement.
    pub(crate) fn retire(&self, target: Option<&TurnIdentity>) -> anyhow::Result<Arc<()>> {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        anyhow::ensure!(
            target.is_none_or(
                |t| t.runtime_generation == *self.generation && t.turn_id == state.latest
            ),
            "Turn has changed"
        );
        anyhow::ensure!(
            state.retirement.upgrade().is_none(),
            "Close already in progress"
        );
        let guard = Arc::new(());
        state.retirement = Arc::downgrade(&guard);
        Ok(guard)
    }

    pub(crate) fn runtime_generation(&self) -> &str {
        &self.generation
    }

    pub(crate) fn user_choice_revision(&self) -> u64 {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .user_choice_revision
    }

    pub(super) fn record_user_choice(&self) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // Startup receipts reject MAX, so exhaustion cannot make an old choice current again.
        state.user_choice_revision = state.user_choice_revision.saturating_add(1);
    }

    /// Resolves once the gate's holder now (a turn or a runtime mutation), if
    /// any, releases it. Unlike [`TurnReleaseSignal`], it never takes the
    /// gate, so it cannot hand the gate to this waiter ahead of a claimant.
    pub(crate) fn active_released(
        &self,
    ) -> Option<impl std::future::Future<Output = ()> + Send + 'static> {
        let mut released = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .active_released
            .clone()?;
        Some(async move {
            // Errs once the sender is dropped with the reservation.
            match released.changed().await {
                Ok(()) | Err(_) => (),
            }
        })
    }

    pub(crate) fn snapshot(&self) -> (u64, Option<TurnIdentity>) {
        let state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        (state.latest, state.active.clone())
    }

    /// False once a newer turn, or a new runtime, replaced `turn`.
    #[cfg(test)]
    pub(crate) fn is_latest(&self, turn: &TurnIdentity) -> bool {
        *self.generation == *turn.runtime_generation && self.snapshot().0 == turn.turn_id
    }

    #[cfg(test)]
    pub(crate) fn active(&self) -> Option<TurnIdentity> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .active
            .clone()
    }

    #[cfg(test)]
    pub(crate) fn latest_turn_id(&self) -> u64 {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .latest
    }
}

pub(super) struct TurnOwnership {
    gate: Arc<Mutex<()>>,
    observer: TurnObserver,
}

impl Default for TurnOwnership {
    fn default() -> Self {
        Self {
            gate: Arc::new(Mutex::new(())),
            observer: TurnObserver {
                generation: uuid::Uuid::new_v4().to_string().into(),
                state: Arc::new(StdMutex::new(TurnState::default())),
            },
        }
    }
}

struct Reservation {
    _guard: OwnedMutexGuard<()>,
    observer: TurnObserver,
    identity: TurnIdentity,
    /// Dropped after the gate guard; its receivers resolve on release.
    released: tokio::sync::watch::Sender<()>,
}

impl Drop for Reservation {
    fn drop(&mut self) {
        let mut state = self
            .observer
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.active.as_ref() == Some(&self.identity) {
            state.active = None;
            state.active_released = None;
        }
    }
}

/// Exclusive bookkeeping capability, deliberately not an execution capability.
pub(crate) struct RuntimeMutationLease {
    _guard: OwnedMutexGuard<()>,
    observer: TurnObserver,
    /// Dropped after the gate guard; its receivers resolve on release.
    _released: tokio::sync::watch::Sender<()>,
}

impl Drop for RuntimeMutationLease {
    fn drop(&mut self) {
        // Nothing else holds the gate while this lease does.
        self.observer
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .active_released = None;
    }
}

/// Non-cloneable execution capability for exactly one runtime and turn.
pub(crate) struct TurnLease {
    pub(crate) input_owner: String,
    pub(crate) pickup: Option<(
        tokio::sync::mpsc::UnboundedSender<crate::protocol::ServerEvent>,
        Box<crate::protocol::ServerEvent>,
    )>,
    reservation: Arc<Reservation>,
    interrupt_baseline: OnceLock<InterruptBaseline>,
    pub(crate) swarm_nudge: SwarmNudge,
    pub(crate) ran_tools: Arc<std::sync::atomic::AtomicBool>,
    pub(crate) stayed_for_work: std::sync::atomic::AtomicBool,
    /// What the provider did that no saved message tells of.
    pub(crate) open_work: super::open_work::OpenWork,
}

struct InterruptBaseline {
    epoch: u64,
    pending: bool,
}

/// A queue may outlive an aborted producer, but must drain before handoff.
pub(crate) struct TurnPublicationPin {
    _reservation: Arc<Reservation>,
}

/// Resolves once no turn holds the reservation. A cancelled server turn drops
/// its [`TurnLease`] only when its task is next polled, so a replacement turn
/// must await this before claiming or it races the stale lease and is rejected.
pub(crate) struct TurnReleaseSignal {
    gate: Arc<Mutex<()>>,
    observer: TurnObserver,
}

impl TurnReleaseSignal {
    /// Acquiring and immediately releasing the gate proves the prior lease was
    /// dropped. Wrap in a timeout: another legitimate turn may hold it.
    #[cfg(test)]
    pub(crate) async fn wait(self) {
        drop(Arc::clone(&self.gate).lock_owned().await);
    }

    /// Claim the next turn as the prior lease drops, keeping the gate from
    /// that moment on so no other claimant takes it first. Wrap in a timeout.
    pub(crate) async fn claim(self) -> anyhow::Result<TurnLease> {
        let guard = Arc::clone(&self.gate).lock_owned().await;
        new_lease(guard, &self.observer)
    }
}

impl std::fmt::Debug for TurnPublicationPin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("TurnPublicationPin")
            .field(&self._reservation.identity)
            .finish()
    }
}

impl TurnLease {
    pub(crate) fn identity(&self) -> &TurnIdentity {
        &self.reservation.identity
    }

    /// Resolves once this lease and every publication pin of its turn are
    /// dropped. Unlike [`TurnReleaseSignal`], it never takes the gate itself.
    pub(crate) fn released(&self) -> impl std::future::Future<Output = ()> + Send + 'static {
        let mut released = self.reservation.released.subscribe();
        async move {
            // Errs once the sender is dropped with the reservation.
            match released.changed().await {
                Ok(()) | Err(_) => (),
            }
        }
    }

    /// The first stream establishes the baseline for retries and follow-ups.
    /// ActiveTurnGuard clears the flag on exit, but not the fire epoch. A stop
    /// already pending on entry also belongs to this lease, not the next one.
    pub(crate) fn was_interrupted(&self, signal: &InterruptSignal) -> bool {
        let start = self.interrupt_baseline.get_or_init(|| InterruptBaseline {
            epoch: signal.epoch(),
            pending: signal.is_set(),
        });
        start.pending || signal.is_set() || signal.epoch() != start.epoch
    }

    pub(crate) fn publication_pin(&self) -> TurnPublicationPin {
        TurnPublicationPin {
            _reservation: Arc::clone(&self.reservation),
        }
    }
}

impl TurnOwnership {
    pub(super) fn observer(&self) -> TurnObserver {
        self.observer.clone()
    }

    pub(super) fn claim_mutation(&self) -> anyhow::Result<RuntimeMutationLease> {
        let guard = Arc::clone(&self.gate)
            .try_lock_owned()
            .map_err(|_| anyhow::anyhow!("Already processing a message"))?;
        let released = tokio::sync::watch::Sender::new(());
        let mut state = self
            .observer
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        anyhow::ensure!(state.retirement.upgrade().is_none(), "Session closing");
        state.active_released = Some(released.subscribe());
        Ok(RuntimeMutationLease {
            _guard: guard,
            observer: self.observer.clone(),
            _released: released,
        })
    }

    pub(super) fn release_signal(&self) -> TurnReleaseSignal {
        TurnReleaseSignal {
            gate: Arc::clone(&self.gate),
            observer: self.observer.clone(),
        }
    }

    pub(super) fn claim(&self) -> anyhow::Result<TurnLease> {
        let guard = Arc::clone(&self.gate)
            .try_lock_owned()
            .map_err(|_| anyhow::anyhow!("Already processing a message"))?;
        new_lease(guard, &self.observer)
    }

    pub(super) fn validate(&self, lease: &TurnLease) -> anyhow::Result<()> {
        let state = self
            .observer
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        anyhow::ensure!(state.retirement.upgrade().is_none(), "Turn already stopped");
        anyhow::ensure!(
            Arc::ptr_eq(
                &self.gate,
                OwnedMutexGuard::mutex(&lease.reservation._guard)
            ),
            "Turn reservation belongs to another runtime"
        );
        Ok(())
    }
}

fn new_lease(guard: OwnedMutexGuard<()>, observer: &TurnObserver) -> anyhow::Result<TurnLease> {
    let mut state = observer
        .state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    anyhow::ensure!(state.retirement.upgrade().is_none(), "Session closing");
    state.latest = state
        .latest
        .checked_add(1)
        .ok_or_else(|| anyhow::anyhow!("Turn identity exhausted"))?;
    let identity = TurnIdentity {
        runtime_generation: observer.runtime_generation().to_owned(),
        turn_id: state.latest,
    };
    state.active = Some(identity.clone());
    let released = tokio::sync::watch::Sender::new(());
    state.active_released = Some(released.subscribe());
    Ok(TurnLease {
        input_owner: String::new(),
        pickup: None,
        interrupt_baseline: OnceLock::new(),
        swarm_nudge: Default::default(),
        ran_tools: Default::default(),
        stayed_for_work: Default::default(),
        open_work: Default::default(),
        reservation: Arc::new(Reservation {
            _guard: guard,
            observer: observer.clone(),
            identity,
            released,
        }),
    })
}

#[cfg(test)]
#[path = "turn_ownership_tests.rs"]
mod tests;

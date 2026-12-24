// Purpose: Track weak providers and signal handles and deliver cancel, background and queue controls without locking the agent.
// Invariants: Move registrations on rename, preserve cancellation epochs and update durable interrupts before discarding them.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/state/control.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/mobile_push.rs
// ├── crates/jcode-app-core/src/server/state/interrupts.rs
// ├── crates/jcode-app-core/src/turn_cancel_registry.rs
// ├── crates/jcode-app-core/src/turn_cancel_registry/remote.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/soft_interrupt_store.rs
// ├── external: anyhow [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/state/control.rs
// ├── crates/jcode-app-core/src/server/headless.rs
// ├── crates/jcode-app-core/src/server/headless_recovery.rs
// ├── crates/jcode-app-core/src/server/session_reload_signals.rs
// └── crates/jcode-app-core/src/server/state.rs
use super::interrupts::enqueue_soft_interrupt;
use crate::provider::Provider;
use jcode_agent_runtime::{
    InterruptSignal, SoftInterruptMessage, SoftInterruptQueue, SoftInterruptSource,
};

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex as StdMutex, Weak};

/// Process-global registry mapping session id -> background-tool signal.
///
/// The background-tool ("move tool to background", Alt+B/Ctrl+B) signal lives on
/// the `Agent`, so a `SessionControlHandle` can normally only obtain it by
/// locking the agent mutex. When a turn is busy (e.g. running `await_members`),
/// `refresh_session_control_handle` falls back to a lock-free `cancel_only`
/// handle that historically dropped the background signal entirely, which made
/// Alt+B/Ctrl+B silently no-op (`BACKGROUND_TOOL_SIGNAL_FIRE result=no_signal_handle`).
///
/// This registry is populated every time a full `SessionControlHandle` is built
/// (which always has both the session id and the correct signal), so the
/// lock-free fallback can still fire the background signal without the agent
/// lock. Entries are keyed by session id; renames/removals reuse
/// [`rename_background_tool_signal`]/[`remove_background_tool_signal`] alongside
/// the existing shutdown-signal lifecycle.
static BACKGROUND_TOOL_SIGNALS: LazyLock<StdMutex<HashMap<String, InterruptSignal>>> =
    LazyLock::new(|| StdMutex::new(HashMap::new()));

// The Agent keeps its provider Arc stable across model/account/route changes.
// Key by session rather than connection so a busy reattachment cannot accidentally
// configure the connection's provisional provider. Only weak references: a
// registered control must not keep an idle session alive.
static SESSION_PROVIDERS: LazyLock<StdMutex<HashMap<String, Weak<dyn Provider>>>> =
    LazyLock::new(|| StdMutex::new(HashMap::new()));

pub(in crate::server) fn provider_for_session(session_id: &str) -> Option<Arc<dyn Provider>> {
    SESSION_PROVIDERS
        .lock()
        .unwrap_or_else(|poisoned| {
            crate::logging::warn("Recovering poisoned session provider registry");
            poisoned.into_inner()
        })
        .get(session_id)?
        .upgrade()
}

/// Register (or replace) the background-tool signal for a session.
pub(crate) fn register_background_tool_signal(session_id: &str, signal: InterruptSignal) {
    if let Ok(mut map) = BACKGROUND_TOOL_SIGNALS.lock() {
        map.insert(session_id.to_string(), signal);
    }
}

/// Look up the registered background-tool signal for a session, if any.
pub(crate) fn background_tool_signal_for_session(session_id: &str) -> Option<InterruptSignal> {
    let Ok(signals) = BACKGROUND_TOOL_SIGNALS.lock() else {
        crate::logging::warn("Could not read poisoned background tool signal registry");
        return None;
    };
    signals.get(session_id).cloned()
}

/// Move a session's out-of-band control registrations to a new session id.
pub(in crate::server) fn rename_background_tool_signal(old_session_id: &str, new_session_id: &str) {
    if old_session_id == new_session_id {
        return;
    }
    if let Ok(mut map) = SESSION_PROVIDERS.lock()
        && let Some(provider) = map.remove(old_session_id)
    {
        map.insert(new_session_id.to_string(), provider);
    }
    if let Ok(mut map) = BACKGROUND_TOOL_SIGNALS.lock()
        && let Some(signal) = map.remove(old_session_id)
    {
        map.insert(new_session_id.to_string(), signal);
    }
}

/// Drop a session's out-of-band control registrations.
pub(in crate::server) fn remove_background_tool_signal(session_id: &str) {
    if let Ok(mut map) = SESSION_PROVIDERS.lock() {
        map.remove(session_id);
    }
    if let Ok(mut map) = BACKGROUND_TOOL_SIGNALS.lock() {
        map.remove(session_id);
    }
}

/// Lock-free control-plane handles for a live session.
///
/// This intentionally exposes only out-of-band controls that are safe to use
/// while a turn owns the Agent mutex. Stateful operations such as history
/// mutation, model changes, or direct tool execution should continue to
/// coordinate through the Agent lock after the turn is idle/stopped.
#[derive(Clone)]
pub struct SessionControlHandle {
    pub session_id: String,
    soft_interrupt_queue: SoftInterruptQueue,
    background_tool_signal: Option<InterruptSignal>,
    stop_current_turn_signal: InterruptSignal,
}

impl SessionControlHandle {
    /// The provider uses interior synchronization for request configuration.
    /// Never use this to mutate conversation state or an already-sent request.
    pub fn with_provider(self, provider: Arc<dyn Provider>) -> Self {
        if let Ok(mut map) = SESSION_PROVIDERS.lock() {
            map.retain(|_, provider| provider.strong_count() > 0);
            map.insert(self.session_id.clone(), Arc::downgrade(&provider));
        }
        self
    }

    pub fn provider_handle(&self) -> Option<Arc<dyn Provider>> {
        provider_for_session(&self.session_id)
    }

    pub fn new(
        session_id: impl Into<String>,
        soft_interrupt_queue: SoftInterruptQueue,
        background_tool_signal: InterruptSignal,
        stop_current_turn_signal: InterruptSignal,
    ) -> Self {
        let session_id = session_id.into();
        // Mirror the signal into the process-global registry so the lock-free
        // `cancel_only` fallback (used while the agent mutex is busy, e.g. during
        // `await_members`) can still fire it. Without this, Alt+B/Ctrl+B silently
        // no-ops for busy turns.
        register_background_tool_signal(&session_id, background_tool_signal.clone());
        Self {
            session_id,
            soft_interrupt_queue,
            background_tool_signal: Some(background_tool_signal),
            stop_current_turn_signal,
        }
    }

    pub fn cancel_only(
        session_id: impl Into<String>,
        soft_interrupt_queue: SoftInterruptQueue,
        stop_current_turn_signal: InterruptSignal,
    ) -> Self {
        Self {
            session_id: session_id.into(),
            soft_interrupt_queue,
            background_tool_signal: None,
            stop_current_turn_signal,
        }
    }

    pub fn queue_soft_interrupt(
        &self,
        content: String,
        images: Vec<(String, String)>,
        urgent: bool,
        source: SoftInterruptSource,
    ) -> bool {
        enqueue_soft_interrupt(
            &self.session_id,
            &self.soft_interrupt_queue,
            SoftInterruptMessage {
                content,
                images,
                urgent,
                source,
                client_id: None,
            },
            true,
        )
    }

    pub fn queue_soft_interrupt_with_id(
        &self,
        content: String,
        images: Vec<(String, String)>,
        urgent: bool,
        source: SoftInterruptSource,
        client_id: Option<String>,
    ) -> bool {
        enqueue_soft_interrupt(
            &self.session_id,
            &self.soft_interrupt_queue,
            SoftInterruptMessage {
                content,
                images,
                urgent,
                source,
                client_id,
            },
            crate::soft_interrupt_store::only_queued_here(source),
        )
    }

    /// Soft interrupts queued and not yet injected.
    pub fn pending_soft_interrupt_count(&self) -> usize {
        self.soft_interrupt_queue
            .lock()
            .map(|queue| queue.len())
            .unwrap_or(0)
    }

    /// Remove live and persisted interrupts whose caller id is in `client_ids`.
    /// Storage or queue failures return an error without a cancellation verdict.
    ///
    /// Injection drains the queue under the same lock, so each requested id is
    /// reported exactly once: in `cancelled` if it was still queued, otherwise
    /// in `not_queued` (already injected, or never queued here). Order follows
    /// the request, and duplicate requested ids are reported once.
    pub fn cancel_soft_interrupts_by_id(
        &self,
        client_ids: &[String],
    ) -> anyhow::Result<(Vec<String>, Vec<String>)> {
        let mut requested: Vec<String> = Vec::new();
        for id in client_ids {
            if !requested.contains(id) {
                requested.push(id.clone());
            }
        }
        let mut queue = self
            .soft_interrupt_queue
            .lock()
            .map_err(|_| anyhow::anyhow!("Soft interrupt queue is unavailable"))?;
        // A snapshot may hold the same input as the live queue.
        let mut removed =
            crate::soft_interrupt_store::remove_by_client_ids(&self.session_id, &requested)?;
        queue.retain(|message| match &message.client_id {
            Some(id) if requested.contains(id) => {
                removed.push(id.clone());
                false
            }
            _ => true,
        });
        let (cancelled, not_queued): (Vec<String>, Vec<String>) =
            requested.into_iter().partition(|id| removed.contains(id));
        crate::logging::info(&format!(
            "SOFT_INTERRUPT_QUEUE_CANCEL_BY_ID session={} cancelled={} not_queued={}",
            self.session_id,
            cancelled.len(),
            not_queued.len()
        ));
        Ok((cancelled, not_queued))
    }

    pub fn clear_soft_interrupts(&self) -> anyhow::Result<()> {
        let mut queue = self
            .soft_interrupt_queue
            .lock()
            .map_err(|_| anyhow::anyhow!("Soft interrupt queue is unavailable"))?;
        crate::soft_interrupt_store::clear(&self.session_id)?;
        let cleared = queue.len();
        queue.clear();
        crate::logging::info(&format!(
            "SOFT_INTERRUPT_QUEUE_CLEAR session={} cleared={}",
            self.session_id, cleared
        ));
        Ok(())
    }

    /// Fire the stop-current-turn signal. Returns the signal's fire epoch so
    /// callers that schedule a deferred [`reset_cancel_if_epoch`](Self::reset_cancel_if_epoch)
    /// can avoid erasing a newer cancel that fired in the meantime (issue #428).
    ///
    /// Also fires every cancel signal registered for currently running turns
    /// of this session. The handle's own signal can be a stale instance that
    /// the streaming turn never observes (reattach after reload/disconnect,
    /// server-initiated turns, headless recovery), which used to make Esc show
    /// "Interrupting..." while the model kept generating for minutes
    /// (issue #428).
    pub fn request_cancel(&self) -> u64 {
        crate::logging::info(&format!(
            "SESSION_CANCEL_SIGNAL_FIRE session={}",
            self.session_id
        ));
        crate::mobile_push::mark_cancelled(&self.session_id);
        self.stop_current_turn_signal.fire();
        let active_turn_signals =
            crate::turn_cancel_registry::active_turn_signals(&self.session_id);
        let mut fired_active = 0usize;
        for signal in &active_turn_signals {
            if signal.same_instance(&self.stop_current_turn_signal) {
                continue;
            }
            signal.fire();
            fired_active += 1;
        }
        if fired_active > 0 {
            crate::logging::info(&format!(
                "SESSION_CANCEL_ACTIVE_TURN_SIGNALS_FIRED session={} fired={} registered={}",
                self.session_id,
                fired_active,
                active_turn_signals.len()
            ));
        }
        // Signal locally before callbacks: a remote request registering during
        // Stop can observe the signal even if it missed the callback snapshot.
        // Losing the mobile connection alone does not fire either path.
        crate::turn_cancel_registry::remote::fire(&self.session_id);
        self.stop_current_turn_signal.epoch()
    }

    pub fn reset_cancel(&self) {
        crate::logging::info(&format!(
            "SESSION_CANCEL_SIGNAL_RESET session={}",
            self.session_id
        ));
        self.stop_current_turn_signal.reset();
    }

    /// Reset the cancel signal only if no newer cancel fired since `epoch`
    /// was captured from [`request_cancel`](Self::request_cancel). Timed
    /// resets (used when the running turn is not owned by this connection)
    /// must use this instead of [`reset_cancel`](Self::reset_cancel):
    /// an unconditional deferred reset can erase a newer, not-yet-observed
    /// cancel, making repeated Esc presses appear to be ignored (issue #428).
    pub fn reset_cancel_if_epoch(&self, epoch: u64) -> bool {
        let reset = self.stop_current_turn_signal.reset_if_epoch(epoch);
        crate::logging::info(&format!(
            "SESSION_CANCEL_SIGNAL_RESET session={} epoch={} applied={}",
            self.session_id, epoch, reset
        ));
        reset
    }

    pub fn request_background_current_tool(&self) -> bool {
        // Prefer the directly-held signal; fall back to the process-global
        // registry for lock-free (`cancel_only`) handles built while the agent
        // mutex was busy. This is what makes Alt+B/Ctrl+B work during a busy
        // turn such as `await_members`.
        let signal = self
            .background_tool_signal
            .clone()
            .or_else(|| background_tool_signal_for_session(&self.session_id));
        if let Some(signal) = signal {
            signal.fire();
            crate::logging::info(&format!(
                "BACKGROUND_TOOL_SIGNAL_FIRE session={} result=sent",
                self.session_id
            ));
            true
        } else {
            crate::logging::warn(&format!(
                "BACKGROUND_TOOL_SIGNAL_FIRE session={} result=no_signal_handle",
                self.session_id
            ));
            false
        }
    }

    pub fn stop_current_turn_signal(&self) -> InterruptSignal {
        self.stop_current_turn_signal.clone()
    }
}

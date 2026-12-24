// Purpose: Track active turn owners, pending stops and queued interleaves, and re-export the live progress types.
// Invariants: Scope cancellation to tenant, session and turn. The inbox of a turn has a fixed limit.
// Outbound module/file tree:
// crates/jcode-serverless/src/gateway/cancellation.rs
// ├── crates/jcode-serverless/src/gateway.rs
// ├── crates/jcode-serverless/src/gateway/cancellation/live_progress.rs
// ├── crates/jcode-serverless/src/gateway/cancellation/routes.rs
// ├── crates/jcode-serverless/src/gateway/cancellation_part_01.rs
// ├── crates/jcode-serverless/src/gateway/turn_isolation_tests.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-serverless/src/gateway/cancellation.rs
// ├── crates/jcode-serverless/src/gateway.rs
// ├── crates/jcode-serverless/src/gateway/admin.rs
// ├── crates/jcode-serverless/src/gateway/admin_reads.rs
// ├── crates/jcode-serverless/src/gateway/cancellation/routes.rs
// ├── crates/jcode-serverless/src/gateway/cancellation_part_01.rs
// ├── crates/jcode-serverless/src/gateway/metrics.rs
// ├── crates/jcode-serverless/src/gateway/sessions.rs
// ├── crates/jcode-serverless/src/gateway/turn_stream.rs
// ├── crates/jcode-serverless/src/gateway/turns.rs
// ├── crates/jcode-serverless/src/gateway/turns_tests/streaming.rs
// ├── crates/jcode-tui/src/tui/app/replay/facts.rs
// └── crates/jcode-tui/src/tui/app/replay_live.rs
//! Turn-token cancellation, separate from transport connection lifetime.
use super::*;
use tokio::sync::watch;

mod live_progress;
pub use live_progress::{
    InterleaveRequest, LiveInterleaves, LiveTurnEvent, LiveTurnProgress, LiveVaultSync,
    live_event_reporter, live_execution_reporter, live_interleave_receiver, live_interleave_taker,
    live_text_reporter, live_usage_reporter, live_video_preview_reporter, live_worker_reporter,
    report_live_usage,
};
pub(super) use live_progress::{LiveProgress, current_progress, with_live_progress};

type Key = (String, String, String);
#[derive(Default)]
struct State {
    active: HashMap<Key, (watch::Sender<bool>, Arc<LiveProgress>)>,
    cancelled: HashMap<Key, Instant>,
}
#[derive(Default)]
pub(super) struct TurnCancellations(StdMutex<State>);
pub(super) struct ActiveTurn {
    registry: Arc<TurnCancellations>,
    key: Key,
    pub(super) signal: watch::Receiver<bool>,
    pub(super) progress: Arc<LiveProgress>,
}

/// Most interleaves a single turn may hold before the agent drains them.
const MAX_PENDING_INTERLEAVES: usize = 32;

impl TurnCancellations {
    /// Queue an interleave for an active turn. False when the turn is not
    /// running (finished or never registered) or its inbox is full.
    pub(super) fn interleave(
        &self,
        tenant: &str,
        session: &str,
        token: &str,
        request: InterleaveRequest,
    ) -> bool {
        let state = self.0.lock().unwrap_or_else(|error| error.into_inner());
        let key = crate::isolation::turn_key(tenant, session, token);
        let Some((_, progress)) = state.active.get(&key) else {
            return false;
        };
        let mut p = progress.snapshot();
        if p.inbox.len() >= MAX_PENDING_INTERLEAVES {
            return false;
        }
        p.inbox.push(request);
        drop(p);
        progress.inbox_ready.notify_one();
        true
    }

    /// Only for reattaching the authenticated tenant to this specific session.
    /// Legacy, untokened turns still count as busy, but cannot be reattached.
    pub(super) fn active_turn_id(&self, tenant: &str, session: &str) -> Option<String> {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .active
            .keys()
            .find(|(owner, id, _)| owner == tenant && id == session)
            .map(|(_, _, token)| token.clone())
    }

    /// Only identities leave the registry, never turn/cancellation tokens.
    pub(super) fn working_sessions(&self) -> Vec<(String, String)> {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .active
            .keys()
            .map(|(tenant, session, _)| (tenant.clone(), session.clone()))
            .collect()
    }

    pub(super) fn register(
        self: &Arc<Self>,
        tenant: &str,
        session: &str,
        token: &str,
    ) -> Result<ActiveTurn> {
        let mut state = self.0.lock().unwrap_or_else(|error| error.into_inner());
        anyhow::ensure!(
            !state
                .active
                .keys()
                .any(|(t, s, _)| t == tenant && s == session),
            "session already has an active turn"
        );
        state
            .cancelled
            .retain(|_, at| at.elapsed() < Duration::from_secs(60));
        let key = crate::isolation::turn_key(tenant, session, token);
        let cancelled = state.cancelled.contains_key(&key);
        let (sender, signal) = watch::channel(cancelled);
        let progress = Arc::new(LiveProgress::default());
        state
            .active
            .insert(key.clone(), (sender, Arc::clone(&progress)));
        Ok(ActiveTurn {
            registry: Arc::clone(self),
            key,
            signal,
            progress,
        })
    }

    /// Only retire the named predecessor. Never chase a new owner that won
    /// registration while the predecessor was unwinding.
    pub(super) async fn register_superseding(
        self: &Arc<Self>,
        tenant: &str,
        session: &str,
        token: &str,
        previous: &str,
    ) -> Result<ActiveTurn> {
        let stale = {
            let state = self.0.lock().unwrap_or_else(|error| error.into_inner());
            let key = crate::isolation::turn_key(tenant, session, previous);
            state.active.get(&key).map(|(signal, _)| {
                signal.send_replace(true);
                signal.subscribe()
            })
        };
        // Removal drops the only sender. A repeated Stop is not removal.
        if let Some(mut stale) = stale {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
            while let Ok(Ok(())) = tokio::time::timeout_at(deadline, stale.changed()).await {}
        }
        self.register(tenant, session, token)
    }

    /// Only for the authenticated admin transcript. Never return the turn token.
    pub(super) fn admin_progress(&self, tenant: &str, session: &str) -> Option<LiveTurnProgress> {
        let progress = self
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .active
            .iter()
            .find(|((t, s, _), _)| t == tenant && s == session)
            .map(|(_, (_, p))| Arc::clone(p))?;
        let p = progress.snapshot();
        Some(LiveTurnProgress {
            served_account: None,
            served_model: None,
            serving_updates: Default::default(),
            execution_machine: None,
            silent_video_preview: p.silent_video_preview,
            text: p.text.clone(),
            events: p.events.clone(),
            worker_live: p.worker_live.clone(),
            input_tokens: p.input_tokens,
            output_tokens: p.output_tokens,
            seq: p.seq,
            inbox: Vec::new(),
            recovery_events: p.recovery_events,
            vault_sync_requested: false,
            delivery_lost: false,
            committed: p.committed,
        })
    }

    pub(super) fn progress(
        &self,
        tenant: &str,
        session: &str,
        token: &str,
    ) -> Option<LiveTurnProgress> {
        let progress = self.live_progress(tenant, session, token)?;
        Some(progress.snapshot().clone())
    }

    /// Unlike ordinary /progress polling, /result replaces the original
    /// response stream. The GET can observe a final answer but never a receipt.
    pub(super) fn result_progress(
        &self,
        tenant: &str,
        session: &str,
        token: &str,
    ) -> Option<LiveTurnProgress> {
        let progress = self.live_progress(tenant, session, token)?;
        let mut p = progress.snapshot();
        p.delivery_lost = true;
        Some(p.clone())
    }

    fn live_progress(&self, tenant: &str, session: &str, token: &str) -> Option<Arc<LiveProgress>> {
        let state = self.0.lock().unwrap_or_else(|error| error.into_inner());
        let key = crate::isolation::turn_key(tenant, session, token);
        state
            .active
            .get(&key)
            .map(|(_, progress)| Arc::clone(progress))
    }

    pub(super) fn cancel(&self, tenant: &str, session: &str, token: &str) -> Result<()> {
        let mut state = self.0.lock().unwrap_or_else(|error| error.into_inner());
        let key = crate::isolation::turn_key(tenant, session, token);
        if let Some((signal, _)) = state.active.get(&key) {
            signal.send_replace(true);
            return Ok(());
        }
        // Stop may win the race against the turn POST. Retain a bounded,
        // short-lived tombstone so the late POST cannot execute after Stop.
        state
            .cancelled
            .retain(|_, at| at.elapsed() < Duration::from_secs(60));
        anyhow::ensure!(
            state
                .cancelled
                .keys()
                .filter(|(owner, _, _)| owner == tenant)
                .count()
                < 256
                || state.cancelled.contains_key(&key),
            "too many cancellation requests"
        );
        state.cancelled.insert(key, Instant::now());
        Ok(())
    }
}
impl Drop for ActiveTurn {
    fn drop(&mut self) {
        self.registry
            .0
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .active
            .remove(&self.key);
    }
}

mod routes;
pub(super) use routes::{handle_cancel, handle_interleave, handle_progress};

#[cfg(test)]
#[path = "cancellation_part_01.rs"]
mod tests;

#[cfg(test)]
#[path = "turn_isolation_tests.rs"]
mod turn_isolation_tests;

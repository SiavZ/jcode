// Purpose: Track active turn owners, pending stops, interleaves and live activity reporters.
// Invariants: Scope cancellation to tenant, session and turn and exclude the pending inbox from serialization.
// Outbound module/file tree:
// crates/jcode-serverless/src/gateway/cancellation.rs
// ├── crates/jcode-serverless/src/gateway.rs
// ├── crates/jcode-serverless/src/gateway/cancellation/routes.rs
// ├── crates/jcode-serverless/src/gateway/cancellation_part_01.rs
// ├── crates/jcode-serverless/src/gateway/turn_isolation_tests.rs
// ├── external: anyhow [runtime]
// ├── external: serde [runtime]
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
// ├── crates/jcode-tui/src/tui/app/replay/facts.rs
// └── crates/jcode-tui/src/tui/app/replay_live.rs
//! Turn-token cancellation, separate from transport connection lifetime.
use super::*;
use std::collections::BTreeMap;
use tokio::sync::{Notify, watch};

/// Process-local state. Snapshots sent to clients never own a listener.
/// Each turn has one SSE writer and one inbox drain. notify_one retains a
/// permit across startup and coalesces bursts while either is busy.
#[derive(Default)]
pub(super) struct LiveProgress {
    data: StdMutex<LiveTurnProgress>,
    pub(super) changed: Notify,
    inbox_ready: Notify,
    /// The submitting relay can only resync its own named login. Never put
    /// this authorization in a serializable progress or recovery snapshot.
    pub(super) renewal_account: std::sync::OnceLock<String>,
}

impl LiveProgress {
    pub(super) fn snapshot(&self) -> std::sync::MutexGuard<'_, LiveTurnProgress> {
        self.data.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(super) fn update<T>(&self, edit: impl FnOnce(&mut LiveTurnProgress) -> T) -> T {
        let mut p = self.snapshot();
        let before = p.seq;
        let result = edit(&mut p);
        let changed = p.seq != before;
        drop(p);
        if changed {
            self.changed.notify_one();
        }
        result
    }
}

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

/// Snapshot for streaming progress, reconnects and older polling clients.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LiveTurnProgress {
    /// Same non-secret vault identity as TurnResult, available after the
    /// coordinator's first accepted inference and updated on account rotation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub served_account: Option<String>,
    /// Model of the same accepted native inference, not the submitted route.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub served_model: Option<String>,
    /// In-process SSE buffering and ordering, never replayable agent activity.
    #[doc(hidden)]
    #[serde(skip)]
    pub serving_updates: super::serving::ServingUpdates,
    /// The selected reverse worker's display name. Empty clears a detached
    /// worker, absent means unchanged on a delta (or an older gateway).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution_machine: Option<String>,
    /// An optional display hint, independent of assistant output and replay safety.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub silent_video_preview: bool,
    /// Prompt tokens (including cache reads/writes) of the current model request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_tokens: Option<u64>,
    /// Output tokens of the current model request, estimated while streaming.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_tokens: Option<u64>,
    /// Assistant text streamed so far in this turn, so clients can render it
    /// live before the turn POST returns the final reply.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    /// Ordered display activity (text, reasoning, tool calls and results) so
    /// clients can render the remote agent loop like a local turn. `text`
    /// stays for older clients; clients that see `events` render from them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub events: Vec<LiveTurnEvent>,
    /// Replaceable display state, not replayable events. Never accumulate an
    /// entire todo card per second or mistake a worker update for model output.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub worker_live: BTreeMap<String, jcode_protocol::SwarmLiveStatus>,
    /// Bumped on every update so clients can skip unchanged snapshots.
    #[serde(default)]
    pub seq: u64,
    /// Interleaves posted by the submitting client, waiting for the agent's
    /// next safe injection point. Never serialized back to clients.
    #[serde(skip)]
    pub inbox: Vec<InterleaveRequest>,
    /// Only negotiated clients can deserialize new event variants.
    #[serde(skip)]
    pub recovery_events: bool,
    /// SSE control only. A progress/result lookup is read-only and must never
    /// authorize a credential exchange, even after a stream disconnect.
    #[serde(skip)]
    pub vault_sync_requested: bool,
    /// The original response can no longer deliver a one-use handoff receipt.
    /// This is per-leg transport state, not work or client-visible progress.
    #[serde(skip)]
    pub delivery_lost: bool,
    /// A durable worker assignment, an admitted handoff or a requested vault
    /// write can predate any model output on the current SSE connection.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub committed: bool,
}

impl LiveTurnProgress {
    /// Status and todo snapshots may arrive before inference even starts.
    pub fn observed_work(&self) -> bool {
        self.committed
            || !self.text.is_empty()
            || self.input_tokens.is_some_and(|n| n > 0)
            || self.output_tokens.is_some_and(|n| n > 0)
            || self.events.iter().any(|event| {
                !matches!(
                    event,
                    LiveTurnEvent::Todos { .. }
                        | LiveTurnEvent::Retrying { .. }
                        | LiveTurnEvent::RetryRollback { .. }
                )
            })
    }
}

/// A message the user sent while a remote turn is running, to be injected at
/// the agent's next safe point (after the current tool, before the next model
/// call) exactly like a local soft interrupt.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct InterleaveRequest {
    pub content: String,
    /// Client input can be typed or voice input, never a machine notice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_role: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<(String, String)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
}

/// Most interleaves a single turn may hold before the agent drains them.
const MAX_PENDING_INTERLEAVES: usize = 32;

/// One display event of a remote turn, mirroring the agent's client events.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LiveTurnEvent {
    Retrying {
        attempt: u32,
        max: u32,
        delay_ms: u64,
    },
    RetryRollback {
        attempt: u32,
        max: u32,
    },
    Text {
        text: String,
    },
    Reasoning {
        text: String,
    },
    ReasoningDone {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        duration_secs: Option<f64>,
    },
    ToolStart {
        id: String,
        name: String,
    },
    ToolInput {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        delta: String,
    },
    ToolExec {
        id: String,
    },
    ToolDone {
        id: String,
        output: String,
        #[serde(default)]
        is_error: bool,
    },
    /// Full stored card, independent of truncated model-facing tool output.
    Todos {
        payload: String,
    },
    /// A human interleave or a machine notice was injected remotely.
    Interleaved {
        content: String,
        /// New gateways send `user` for typed input. Missing means legacy.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        display_role: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        client_ids: Vec<String>,
    },
}

impl Eq for LiveTurnEvent {}

/// Largest tool output relayed live. The model still sees the full output.
const MAX_LIVE_TOOL_OUTPUT: usize = 64 * 1024;

tokio::task_local! { static LIVE_PROGRESS: Arc<LiveProgress>; }

/// Outside a gateway turn the task-local is intentionally unbound.
pub(super) fn current_progress() -> Option<Arc<LiveProgress>> {
    #[expect(
        clippy::manual_ok_err,
        reason = "an unbound task-local means no gateway turn, not a failure"
    )]
    match LIVE_PROGRESS.try_with(Arc::clone) {
        Ok(progress) => Some(progress),
        Err(_) => None, /* outside a gateway turn */
    }
}

/// Spawned workers do not inherit task locals. They can request a sync from
/// their own coordinator, but must not keep its stream alive or write to it.
#[derive(Clone, Default)]
pub struct LiveVaultSync(std::sync::Weak<LiveProgress>);

impl LiveVaultSync {
    pub fn capture() -> Self {
        Self(match LIVE_PROGRESS.try_with(Arc::downgrade) {
            Ok(progress) => progress,
            Err(_) => std::sync::Weak::new(), /* outside a gateway turn */
        })
    }

    pub fn worker_dispatched(&self) {
        if let Some(progress) = self.0.upgrade() {
            progress.update(|p| {
                p.committed = true;
                p.seq += 1;
            });
        }
    }

    /// A local OAuth refresh may already have superseded the proxy's login.
    /// Asking for a vault write is itself a side effect. Commit to this turn
    /// before emitting the request, even if inference hasn't started yet.
    pub fn request_renewal(&self, account_key: &str) -> bool {
        let Some(progress) = self.0.upgrade() else {
            return false;
        };
        if progress.renewal_account.get().map(String::as_str) != Some(account_key) {
            return false;
        }
        progress.update(|p| {
            if p.delivery_lost || p.vault_sync_requested {
                return false;
            }
            p.committed = true;
            p.vault_sync_requested = true;
            p.seq += 1;
            true
        })
    }

    pub fn request(&self) -> bool {
        let Some(progress) = self.0.upgrade() else {
            return false;
        };
        progress.update(|p| {
            if !p.observed_work() {
                return false;
            }
            if !p.vault_sync_requested {
                p.vault_sync_requested = true;
                p.seq += 1;
            }
            true
        })
    }
}

/// Run a turn executor with live progress reporting bound to `progress`.
pub(super) async fn with_live_progress<T>(
    progress: Arc<LiveProgress>,
    f: impl std::future::Future<Output = T>,
) -> T {
    LIVE_PROGRESS.scope(progress, f).await
}

/// Publish live token counters for the turn currently executing on this task.
/// A no-op outside a gateway turn.
pub fn report_live_usage(input_tokens: Option<u64>, output_tokens: Option<u64>) {
    if let Some(report) = live_usage_reporter() {
        report(input_tokens, output_tokens);
    }
}

/// Keep the display hint on this turn's authenticated progress only. No
/// workspace path, worker identity token, or tool input belongs here.
pub fn live_execution_reporter() -> Option<impl Fn(Option<String>) + Send + Sync + 'static> {
    let progress = current_progress()?;
    Some(move |machine: Option<String>| {
        #[expect(
            clippy::unwrap_or_default,
            reason = "a rejected or absent machine name clears the hint"
        )]
        let machine = machine
            .filter(|name| {
                name.len() <= 64
                    && name
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
            })
            .unwrap_or_else(String::new);
        progress.update(|p| {
            if p.execution_machine.as_deref().unwrap_or("") != machine {
                p.execution_machine = Some(machine);
                p.seq += 1;
            }
        });
    })
}

/// Relay only the known video notice, never arbitrary provider diagnostics.
pub fn live_video_preview_reporter() -> Option<impl Fn() + Send + Sync + 'static> {
    let progress = current_progress()?;
    Some(move || {
        progress.update(|p| {
            if !p.silent_video_preview {
                p.silent_video_preview = true;
                p.seq += 1;
            }
        });
    })
}

/// Bind the coordinator's worker telemetry to this turn only. Spawned workers
/// must never write their tokens or text to the coordinator's own counters.
pub fn live_worker_reporter()
-> Option<impl Fn(BTreeMap<String, jcode_protocol::SwarmLiveStatus>) + Send + Sync + 'static> {
    let progress = current_progress()?;
    Some(move |workers| {
        progress.update(|p| {
            if p.worker_live != workers {
                p.worker_live = workers;
                p.seq += 1;
            }
        });
    })
}

/// Capture the current turn's live progress sink so streams polled on other
/// tasks can still report. `None` outside a gateway turn.
pub fn live_usage_reporter() -> Option<impl Fn(Option<u64>, Option<u64>) + Send + Sync + 'static> {
    let progress = current_progress()?;
    Some(
        move |input_tokens: Option<u64>, output_tokens: Option<u64>| {
            progress.update(|p| {
                if p.input_tokens == input_tokens && p.output_tokens == output_tokens {
                    return;
                }
                p.input_tokens = input_tokens;
                p.output_tokens = output_tokens;
                p.seq += 1;
            });
        },
    )
}
/// Capture a sink that appends streamed assistant text to the current turn's
/// live progress. `None` outside a gateway turn.
pub fn live_text_reporter() -> Option<impl Fn(&str) + Send + Sync + 'static> {
    let progress = current_progress()?;
    Some(move |delta: &str| {
        if delta.is_empty() {
            return;
        }
        progress.update(|p| {
            p.text.push_str(delta);
            p.seq += 1;
        });
    })
}
/// Capture a sink that appends display events to the current turn's live
/// progress. `None` outside a gateway turn.
pub fn live_event_reporter() -> Option<impl Fn(LiveTurnEvent) + Send + Sync + 'static> {
    let progress = current_progress()?;
    Some(move |mut event: LiveTurnEvent| {
        if let LiveTurnEvent::ToolDone { output, .. } = &mut event
            && output.len() > MAX_LIVE_TOOL_OUTPUT
        {
            let mut end = MAX_LIVE_TOOL_OUTPUT;
            while !output.is_char_boundary(end) {
                end -= 1;
            }
            output.truncate(end);
            output.push_str("\n… [output truncated for live display]");
        }
        progress.update(|p| {
            if !p.recovery_events
                && matches!(
                    event,
                    LiveTurnEvent::Retrying { .. } | LiveTurnEvent::RetryRollback { .. }
                )
            {
                return;
            }
            p.events.push(event);
            p.seq += 1;
        });
    })
}

/// Capture a drain for interleaves posted to the current turn. `None`
/// outside a gateway turn.
pub fn live_interleave_taker() -> Option<impl Fn() -> Vec<InterleaveRequest> + Send + Sync + 'static>
{
    let progress = current_progress()?;
    Some(move || std::mem::take(&mut progress.snapshot().inbox))
}

/// Wait for an accepted message, draining every message queued so far.
/// Like the synchronous taker, this is bound only to the caller's turn.
pub fn live_interleave_receiver() -> Option<LiveInterleaves> {
    current_progress().map(LiveInterleaves)
}

pub struct LiveInterleaves(Arc<LiveProgress>);

impl LiveInterleaves {
    pub async fn recv(&mut self) -> Vec<InterleaveRequest> {
        loop {
            self.0.inbox_ready.notified().await;
            let batch = std::mem::take(&mut self.0.snapshot().inbox);
            if !batch.is_empty() {
                return batch;
            }
        }
    }
}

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

// Purpose: Coalesce text deltas according to the attention of connected clients.
// Invariants: Preserve event order and flush pending text before other event kinds.
// Outbound module/file tree:
// crates/jcode-app-core/src/stream_batching.rs
// ├── crates/jcode-app-core/src/stream_batching/tests.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/stream_batching.rs
// ├── crates/jcode-app-core/src/agent/stream_request_preparation.rs
// ├── crates/jcode-app-core/src/agent/streaming.rs
// ├── crates/jcode-app-core/src/agent/turn_network_recovery_mpsc.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc/driver.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc_helpers.rs
// ├── crates/jcode-app-core/src/lib.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_admission.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_startup.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests/stream_coalescing.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/state_fanout_tests.rs
// ├── crates/jcode-app-core/src/server/state_fanout_tests/benchmark.rs
// ├── crates/jcode-app-core/src/server/state_turn_delivery_tests.rs
// └── crates/jcode-app-core/src/stream_batching/tests.rs
//! Coalesces streamed text for sessions nobody is looking at.
//!
//! Every text delta the agent publishes wakes the turn's fanout task, then each
//! attached client's writer task, then each client process. A backtrace of the
//! server's worker unparks with four sessions streaming attributed 117 of 160
//! to that first send. When every client attached to a session has reported
//! that its window is unfocused, the same text can travel in one event per
//! [`UNFOCUSED_TEXT_BATCH`] instead, which is the rate those clients redraw
//! streamed text at anyway.
//!
//! Clients that never report focus (older builds, the desktop bridge, SDK and
//! mobile clients) count as focused, so a session with any of them attached is
//! never batched.

use crate::protocol::ServerEvent;
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::Instant;

/// Matches the unfocused client's own streamed-text redraw period.
pub(crate) const UNFOCUSED_TEXT_BATCH: Duration = Duration::from_millis(250);
/// Batch period once every attached client says its window cannot be seen
/// (another workspace, a background multiplexer window, the display off).
/// Matches the hidden client's tick, so text is as current as the client
/// would paint it anyway.
pub(crate) const HIDDEN_TEXT_BATCH: Duration = Duration::from_secs(1);

/// What a connection last said about its window.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Attention {
    Focused,
    /// Not focused, and possibly in view next to the focused window.
    Unfocused,
    /// Not focused and known to be out of sight.
    Hidden,
}

#[derive(Default)]
struct State {
    /// Last report per connection. Absent means "never reported".
    focus: HashMap<String, Attention>,
    /// Sessions whose attached clients are all known to be unfocused, with
    /// the batch period their least hidden client allows.
    batched_sessions: HashMap<String, Duration>,
}

static STATE: LazyLock<Mutex<State>> = LazyLock::new(|| Mutex::new(State::default()));

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Record a client's focus report. Gaining focus stops batching for its session
/// immediately instead of waiting for the next fanout to notice.
///
/// `hidden` only means something for an unfocused client. A window coming
/// back into view shortens the batch period at once for the same reason.
pub(crate) fn set_connection_focus(
    connection_id: &str,
    session_id: &str,
    focused: bool,
    hidden: bool,
) {
    let attention = match (focused, hidden) {
        (true, _) => Attention::Focused,
        (false, true) => Attention::Hidden,
        (false, false) => Attention::Unfocused,
    };
    let mut state = state();
    state.focus.insert(connection_id.to_string(), attention);
    match attention {
        Attention::Focused => {
            state.batched_sessions.remove(session_id);
        }
        Attention::Unfocused => {
            if let Some(period) = state.batched_sessions.get_mut(session_id) {
                *period = UNFOCUSED_TEXT_BATCH;
            }
        }
        Attention::Hidden => {}
    }
}

pub(crate) fn forget_connection(connection_id: &str) {
    state().focus.remove(connection_id);
}

/// Forgets a connection's focus report when its handler ends.
pub(crate) struct ConnectionFocusGuard(pub String);

impl Drop for ConnectionFocusGuard {
    fn drop(&mut self) {
        forget_connection(&self.0);
    }
}

/// Called by the session fanout with the connections it is about to deliver to,
/// so the batching decision follows attach, detach and resume without each of
/// those paths having to maintain it.
pub(crate) fn note_session_targets<'a>(
    session_id: &str,
    connection_ids: impl IntoIterator<Item = &'a String>,
) {
    let mut state = state();
    let mut period = None;
    for connection_id in connection_ids {
        match state.focus.get(connection_id) {
            Some(Attention::Hidden) => {
                period.get_or_insert(HIDDEN_TEXT_BATCH);
            }
            Some(Attention::Unfocused) => period = Some(UNFOCUSED_TEXT_BATCH),
            Some(Attention::Focused) | None => {
                period = None;
                break;
            }
        }
    }
    match period {
        // Looked up first so the per-event path does not allocate.
        Some(period) => match state.batched_sessions.get_mut(session_id) {
            Some(current) => *current = period,
            None => {
                state
                    .batched_sessions
                    .insert(session_id.to_string(), period);
            }
        },
        None => {
            state.batched_sessions.remove(session_id);
        }
    }
}

/// How long streamed text may be held for this session, if it is batched.
pub(crate) fn session_batch_period(session_id: &str) -> Option<Duration> {
    state().batched_sessions.get(session_id).copied()
}

#[cfg(test)]
pub(crate) fn session_batches(session_id: &str) -> bool {
    session_batch_period(session_id).is_some()
}

#[derive(Clone, PartialEq, Eq)]
enum Kind {
    Text,
    Reasoning,
    /// Streamed tool arguments, which the client appends per tool id. A large
    /// file write arrives as hundreds of these.
    ToolInput(Option<String>),
}

impl Kind {
    fn event(self, text: String) -> ServerEvent {
        match self {
            Kind::Text => ServerEvent::TextDelta { text },
            Kind::Reasoning => ServerEvent::ReasoningDelta { text },
            Kind::ToolInput(id) => ServerEvent::ToolInput { id, delta: text },
        }
    }
}

struct Pending {
    kind: Kind,
    text: String,
    flush_at: Instant,
}

/// A turn's event sender that holds back streamed text while the session is
/// batched. Every other event flushes the held text first, so ordering between
/// text and tool calls, completion and errors is unchanged.
pub(crate) struct BatchingSender {
    tx: mpsc::UnboundedSender<ServerEvent>,
    session_id: String,
    /// A lock rather than `&mut self` so the turn loop's many send sites and
    /// its timer branch can share one sender.
    pending: Mutex<Option<Pending>>,
}

impl BatchingSender {
    pub(crate) fn new(tx: mpsc::UnboundedSender<ServerEvent>, session_id: String) -> Self {
        Self {
            tx,
            session_id,
            pending: Mutex::new(None),
        }
    }

    fn pending(&self) -> std::sync::MutexGuard<'_, Option<Pending>> {
        self.pending.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn flush_locked(&self, pending: &mut Option<Pending>) {
        if let Some(pending) = pending.take()
            && self.tx.send(pending.kind.event(pending.text)).is_err()
        {
            crate::logging::info(&format!(
                "Stream receiver disconnected for session {}",
                self.session_id
            ));
        }
    }

    /// The unbatched sender, for events that carry no ordering with the text.
    pub(crate) fn raw(&self) -> &mpsc::UnboundedSender<ServerEvent> {
        &self.tx
    }

    /// When held text must be flushed, if any is held.
    pub(crate) fn deadline(&self) -> Option<Instant> {
        self.pending().as_ref().map(|pending| pending.flush_at)
    }

    pub(crate) fn flush(&self) {
        let mut pending = self.pending();
        self.flush_locked(&mut pending);
    }

    #[allow(clippy::result_large_err)] // mirrors mpsc::UnboundedSender::send for drop-in use
    pub(crate) fn send(
        &self,
        event: ServerEvent,
    ) -> Result<(), Box<mpsc::error::SendError<ServerEvent>>> {
        let (kind, text) = match event {
            ServerEvent::TextDelta { text } => (Kind::Text, text),
            ServerEvent::ReasoningDelta { text } => (Kind::Reasoning, text),
            ServerEvent::ToolInput { id, delta } => (Kind::ToolInput(id), delta),
            other => {
                let mut pending = self.pending();
                self.flush_locked(&mut pending);
                return self.tx.send(other).map_err(Box::new);
            }
        };
        let mut pending = self.pending();
        let Some(period) = session_batch_period(&self.session_id) else {
            self.flush_locked(&mut pending);
            return self.tx.send(kind.event(text)).map_err(Box::new);
        };
        if self.tx.is_closed() {
            *pending = None;
            return Err(Box::new(mpsc::error::SendError(kind.event(text))));
        }
        let now = Instant::now();
        match &mut *pending {
            Some(held) if held.kind == kind => {
                held.text.push_str(&text);
                // A window that came back into view must not wait out a
                // batch that was started while it was hidden.
                held.flush_at = held.flush_at.min(now + period);
                // The timer normally does this. A busy loop that keeps getting
                // deltas before it polls the timer must not hold text longer.
                if now >= held.flush_at {
                    self.flush_locked(&mut pending);
                }
            }
            _ => {
                self.flush_locked(&mut pending);
                *pending = Some(Pending {
                    kind,
                    text,
                    flush_at: now + period,
                });
            }
        }
        Ok(())
    }
}

impl Drop for BatchingSender {
    fn drop(&mut self) {
        self.flush();
    }
}

#[cfg(test)]
mod tests;

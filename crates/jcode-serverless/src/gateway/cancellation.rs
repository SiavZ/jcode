// Purpose: Preserve the cancellation implementation in bounded source parts.
//! Turn-token cancellation, separate from transport connection lifetime.
use super::*;
use tokio::sync::watch;

type Key = (String, String, String);
#[derive(Default)]
struct State {
    active: HashMap<Key, (watch::Sender<bool>, Arc<StdMutex<LiveTurnProgress>>)>,
    cancelled: HashMap<Key, Instant>,
}
#[derive(Default)]
pub(super) struct TurnCancellations(StdMutex<State>);
pub(super) struct ActiveTurn {
    registry: Arc<TurnCancellations>,
    key: Key,
    pub(super) signal: watch::Receiver<bool>,
    pub(super) progress: Arc<StdMutex<LiveTurnProgress>>,
}

/// Live token counters for an in-flight turn, polled by the client while the
/// single request/response turn POST is still open.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LiveTurnProgress {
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
    /// Bumped on every update so clients can skip unchanged snapshots.
    #[serde(default)]
    pub seq: u64,
    /// Interleaves posted by the submitting client, waiting for the agent's
    /// next safe injection point. Never serialized back to clients.
    #[serde(skip)]
    pub inbox: Vec<InterleaveRequest>,
}

/// A message the user sent while a remote turn is running, to be injected at
/// the agent's next safe point (after the current tool, before the next model
/// call) exactly like a local soft interrupt.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct InterleaveRequest {
    pub content: String,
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
    /// A client interleave was injected into the remote agent loop.
    Interleaved {
        content: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        client_ids: Vec<String>,
    },
}

impl Eq for LiveTurnEvent {}

/// Largest tool output relayed live. The model still sees the full output.
const MAX_LIVE_TOOL_OUTPUT: usize = 64 * 1024;

tokio::task_local! { static LIVE_PROGRESS: Arc<StdMutex<LiveTurnProgress>>; }

/// Run a turn executor with live progress reporting bound to `progress`.
pub(super) async fn with_live_progress<T>(
    progress: Arc<StdMutex<LiveTurnProgress>>,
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

/// Capture the current turn's live progress sink so streams polled on other
/// tasks can still report. `None` outside a gateway turn.
pub fn live_usage_reporter() -> Option<impl Fn(Option<u64>, Option<u64>) + Send + Sync + 'static> {
    let progress = match LIVE_PROGRESS.try_with(Arc::clone) {
        Ok(progress) => progress,
        Err(_) => return None, /* outside a gateway turn */
    };
    Some(
        move |input_tokens: Option<u64>, output_tokens: Option<u64>| {
            let mut p = progress.lock().unwrap_or_else(|e| e.into_inner());
            if p.input_tokens == input_tokens && p.output_tokens == output_tokens {
                return;
            }
            p.input_tokens = input_tokens;
            p.output_tokens = output_tokens;
            p.seq += 1;
        },
    )
}
/// Capture a sink that appends streamed assistant text to the current turn's
/// live progress. `None` outside a gateway turn.
pub fn live_text_reporter() -> Option<impl Fn(&str) + Send + Sync + 'static> {
    let progress = match LIVE_PROGRESS.try_with(Arc::clone) {
        Ok(progress) => progress,
        Err(_) => return None, /* outside a gateway turn */
    };
    Some(move |delta: &str| {
        if delta.is_empty() {
            return;
        }
        let mut p = progress.lock().unwrap_or_else(|e| e.into_inner());
        p.text.push_str(delta);
        p.seq += 1;
    })
}
/// Capture a sink that appends display events to the current turn's live
/// progress. `None` outside a gateway turn.
pub fn live_event_reporter() -> Option<impl Fn(LiveTurnEvent) + Send + Sync + 'static> {
    let progress = match LIVE_PROGRESS.try_with(Arc::clone) {
        Ok(progress) => progress,
        Err(_) => return None, /* outside a gateway turn */
    };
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
        let mut p = progress.lock().unwrap_or_else(|e| e.into_inner());
        p.events.push(event);
        p.seq += 1;
    })
}

/// Capture a drain for interleaves posted to the current turn. `None`
/// outside a gateway turn.
pub fn live_interleave_taker() -> Option<impl Fn() -> Vec<InterleaveRequest> + Send + Sync + 'static>
{
    let progress = match LIVE_PROGRESS.try_with(Arc::clone) {
        Ok(progress) => progress,
        Err(_) => return None, /* outside a gateway turn */
    };
    Some(move || std::mem::take(&mut progress.lock().unwrap_or_else(|e| e.into_inner()).inbox))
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
        let key = (tenant.to_string(), session.to_string(), token.to_string());
        let Some((_, progress)) = state.active.get(&key) else {
            return false;
        };
        let mut progress = progress.lock().unwrap_or_else(|e| e.into_inner());
        if progress.inbox.len() >= MAX_PENDING_INTERLEAVES {
            return false;
        }
        progress.inbox.push(request);
        true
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
        let key = (tenant.to_string(), session.to_string(), token.to_string());
        let cancelled = state.cancelled.contains_key(&key);
        let (sender, signal) = watch::channel(cancelled);
        let progress = Arc::new(StdMutex::new(LiveTurnProgress::default()));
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

    /// Register a turn, first cancelling any turn already active for the
    /// session. Used when the submitting client knows the existing turn is
    /// orphaned (its local server restarted, so nobody awaits its response).
    /// Waits briefly for the stale turn to unwind before registering.
    pub(super) async fn register_superseding(
        self: &Arc<Self>,
        tenant: &str,
        session: &str,
        token: &str,
    ) -> Result<ActiveTurn> {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            match self.register(tenant, session, token) {
                Ok(active) => return Ok(active),
                Err(error) if Instant::now() >= deadline => return Err(error),
                Err(_) => {}
            }
            {
                let state = self.0.lock().unwrap_or_else(|error| error.into_inner());
                for ((t, s, _), (signal, _)) in &state.active {
                    if t == tenant && s == session {
                        signal.send_replace(true);
                    }
                }
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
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
        let p = progress.lock().unwrap_or_else(|e| e.into_inner());
        Some(LiveTurnProgress {
            text: p.text.clone(),
            events: p.events.clone(),
            input_tokens: p.input_tokens,
            output_tokens: p.output_tokens,
            seq: p.seq,
            inbox: Vec::new(),
        })
    }

    pub(super) fn progress(
        &self,
        tenant: &str,
        session: &str,
        token: &str,
    ) -> Option<LiveTurnProgress> {
        let state = self.0.lock().unwrap_or_else(|error| error.into_inner());
        let key = (tenant.to_string(), session.to_string(), token.to_string());
        state
            .active
            .get(&key)
            .map(|(_, progress)| progress.lock().unwrap_or_else(|e| e.into_inner()).clone())
    }

    pub(super) fn cancel(&self, tenant: &str, session: &str, token: &str) -> Result<()> {
        let mut state = self.0.lock().unwrap_or_else(|error| error.into_inner());
        let key = (tenant.to_string(), session.to_string(), token.to_string());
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

/// `GET /v1/sessions/<sid>/turns/<tid>/progress`: live counters, 404 once done.
pub(super) async fn handle_progress(
    stream: &mut TcpStream,
    ctx: &TenantContext,
    method: &str,
    session_id: &str,
    turn_id: &str,
    metrics: &Arc<StdMutex<GatewayMetrics>>,
) -> Result<()> {
    if method != "GET" {
        return respond(
            stream,
            "405 Method Not Allowed",
            "text/plain",
            b"method not allowed",
        )
        .await;
    }
    if !valid_session_id(session_id) || !valid_session_id(turn_id) {
        return respond(
            stream,
            "400 Bad Request",
            "text/plain",
            b"invalid session or turn id",
        )
        .await;
    }
    let registry = Arc::clone(
        &metrics
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .cancellations,
    );
    match registry.progress(ctx.tenant_id.as_key(), session_id, turn_id) {
        Some(progress) => {
            let body = serde_json::to_vec(&progress)?;
            respond(stream, "200 OK", "application/json", &body).await
        }
        None => respond(stream, "404 Not Found", "text/plain", b"no active turn").await,
    }
}

/// `POST /v1/sessions/<sid>/turns/<tid>/interleave`: inject a message into
/// the running turn at its next safe point. 409 once the turn has finished,
/// so the client falls back to sending it as the next turn.
pub(super) async fn handle_interleave(
    stream: &mut TcpStream,
    ctx: &TenantContext,
    method: &str,
    session_id: &str,
    turn_id: &str,
    body: &[u8],
    metrics: &Arc<StdMutex<GatewayMetrics>>,
) -> Result<()> {
    if method != "POST" {
        return respond(
            stream,
            "405 Method Not Allowed",
            "text/plain",
            b"method not allowed",
        )
        .await;
    }
    if !valid_session_id(session_id) || !valid_session_id(turn_id) {
        return respond(
            stream,
            "400 Bad Request",
            "text/plain",
            b"invalid session or turn id",
        )
        .await;
    }
    let Ok(request) = serde_json::from_slice::<InterleaveRequest>(body) else {
        return respond(
            stream,
            "400 Bad Request",
            "text/plain",
            b"invalid interleave",
        )
        .await;
    };
    if request.content.trim().is_empty() && request.images.is_empty() {
        return respond(stream, "400 Bad Request", "text/plain", b"empty interleave").await;
    }
    let registry = Arc::clone(
        &metrics
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .cancellations,
    );
    if registry.interleave(ctx.tenant_id.as_key(), session_id, turn_id, request) {
        respond(
            stream,
            "202 Accepted",
            "application/json",
            br#"{"queued":true}"#,
        )
        .await
    } else {
        respond(stream, "409 Conflict", "text/plain", b"turn not running").await
    }
}

include!("cancellation_part_01.rs");

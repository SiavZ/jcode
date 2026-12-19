// Purpose: Probe idle sockets, service keepalive frames and clear invalid response chains.
// Invariants: Bound ping and flush together. Match the connection timestamp under the slot lock and leave the last completion time unchanged on pings.
// Outbound module/file tree:
// crates/jcode-provider-openai-runtime/src/ws_keepalive.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_websocket_prewarm.rs
// ├── crates/jcode-provider-openai-runtime/src/request_modes.rs
// ├── crates/jcode-provider-openai-runtime/src/stream_status.rs
// ├── crates/jcode-provider-openai-runtime/src/ws_idle_policy.rs
// ├── external: futures [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// └── external: tokio-tungstenite [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openai-runtime/src/ws_keepalive.rs
// ├── crates/jcode-provider-openai-runtime/src/account_binding.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/model_selection.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_provider_impl/completion.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_provider_impl/provider.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime/continuation.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime/continuation_response.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime/fresh.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime/replay.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/persistent_cancellation.rs
// └── crates/jcode-provider-openai-runtime/src/openai_tests/socket_state.rs
use super::*;
use crate::ws_idle_policy::WEBSOCKET_PERSISTENT_KEEPALIVE_INTERVAL_SECS;

static WEBSOCKET_PING_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, PartialEq, Eq)]
pub(super) enum PersistentWsHealth {
    Healthy,
    Reconnect {
        reset_reason: &'static str,
        detail: String,
    },
}

fn next_persistent_ws_ping_payload() -> Vec<u8> {
    WEBSOCKET_PING_ID
        .fetch_add(1, AtomicOrdering::Relaxed)
        .to_be_bytes()
        .to_vec()
}

#[derive(Debug, Clone)]
pub(super) struct PersistentWsDiagSnapshot {
    present: bool,
    connected_age_ms: Option<u128>,
    idle_age_ms: Option<u128>,
    message_count: Option<usize>,
    last_input_item_count: Option<usize>,
    previous_response_id_present: Option<bool>,
}

impl PersistentWsDiagSnapshot {
    fn absent() -> Self {
        Self {
            present: false,
            connected_age_ms: None,
            idle_age_ms: None,
            message_count: None,
            last_input_item_count: None,
            previous_response_id_present: None,
        }
    }

    pub(super) fn log_fields(&self) -> String {
        if !self.present {
            return "persistent_ws=absent".to_string();
        }

        format!(
            "persistent_ws=present connected_age_ms={} idle_age_ms={} message_count={} last_input_items={} previous_response_id_present={}",
            self.connected_age_ms
                .map(|value| value.to_string())
                .unwrap_or_else(|| "unknown".to_string()),
            self.idle_age_ms
                .map(|value| value.to_string())
                .unwrap_or_else(|| "unknown".to_string()),
            self.message_count
                .map(|value| value.to_string())
                .unwrap_or_else(|| "unknown".to_string()),
            self.last_input_item_count
                .map(|value| value.to_string())
                .unwrap_or_else(|| "unknown".to_string()),
            self.previous_response_id_present
                .map(|value| value.to_string())
                .unwrap_or_else(|| "unknown".to_string()),
        )
    }
}

impl PersistentWsState {
    pub(super) fn diag_snapshot(&self) -> PersistentWsDiagSnapshot {
        PersistentWsDiagSnapshot {
            present: true,
            connected_age_ms: Some(self.connected_at.elapsed().as_millis()),
            idle_age_ms: Some(self.last_activity_at.elapsed().as_millis()),
            message_count: Some(self.message_count),
            last_input_item_count: Some(self.last_input_item_count),
            previous_response_id_present: Some(!self.last_response_id.is_empty()),
        }
    }
}

pub(super) async fn ensure_persistent_ws_is_healthy(
    state: &mut PersistentWsState,
    verbose: bool,
) -> Result<PersistentWsHealth, String> {
    // Include ping readiness/flush and server-ping replies in the same budget.
    // Otherwise a background keepalive can hold the state mutex indefinitely.
    tokio::time::timeout(
        Duration::from_millis(WEBSOCKET_PERSISTENT_HEALTHCHECK_TIMEOUT_MS),
        persistent_ws_healthcheck(state, verbose),
    )
    .await
    .map_err(|_| {
        format!(
            "healthcheck timeout after {}ms",
            WEBSOCKET_PERSISTENT_HEALTHCHECK_TIMEOUT_MS
        )
    })?
}

async fn persistent_ws_healthcheck(
    state: &mut PersistentWsState,
    verbose: bool,
) -> Result<PersistentWsHealth, String> {
    let response_idle_for = state.last_response_completed_at.elapsed();
    if persistent_ws_idle_requires_reconnect(response_idle_for) {
        jcode_base::logging::info(&format!(
            "Persistent WS idle for {}s; reconnecting before reuse",
            response_idle_for.as_secs()
        ));
        return Ok(PersistentWsHealth::Reconnect {
            reset_reason: "idle_reconnect",
            detail: format!("response_idle_secs={}", response_idle_for.as_secs()),
        });
    }

    let idle_for = state.last_activity_at.elapsed();
    if !persistent_ws_idle_needs_healthcheck(idle_for) {
        return Ok(PersistentWsHealth::Healthy);
    }

    if verbose {
        jcode_base::logging::info(&format!(
            "Persistent WS idle for {}ms; sending healthcheck ping before reuse",
            idle_for.as_millis()
        ));
    }

    let ping_payload = next_persistent_ws_ping_payload();
    state
        .ws_stream
        .send(WsMessage::Ping(ping_payload.clone()))
        .await
        .map_err(|err| format!("healthcheck ping send error: {}", err))?;

    let started_at = Instant::now();
    let timeout = Duration::from_millis(WEBSOCKET_PERSISTENT_HEALTHCHECK_TIMEOUT_MS);

    while started_at.elapsed() < timeout {
        let remaining = timeout.saturating_sub(started_at.elapsed());
        let next_item = tokio::time::timeout(remaining, state.ws_stream.next())
            .await
            .map_err(|_| {
                format!(
                    "healthcheck pong timeout after {}ms",
                    WEBSOCKET_PERSISTENT_HEALTHCHECK_TIMEOUT_MS
                )
            })?;

        match next_item {
            Some(Ok(WsMessage::Pong(payload))) if payload == ping_payload => {
                state.last_activity_at = Instant::now();
                if verbose {
                    jcode_base::logging::info(&format!(
                        "Persistent WS healthcheck pong after {}ms",
                        started_at.elapsed().as_millis()
                    ));
                }
                return Ok(PersistentWsHealth::Healthy);
            }
            Some(Ok(WsMessage::Pong(_))) => {
                // A delayed pong from an earlier probe may be observed before
                // this probe's response. Only the payload-correlated pong proves
                // the socket is currently healthy.
                continue;
            }
            Some(Ok(WsMessage::Ping(payload))) => {
                state
                    .ws_stream
                    .send(WsMessage::Pong(payload))
                    .await
                    .map_err(|err| format!("healthcheck pong send error: {}", err))?;
                state.last_activity_at = Instant::now();
            }
            Some(Ok(WsMessage::Close(frame))) => {
                let detail = frame
                    .map(|frame| format!("close_code={} close_reason={}", frame.code, frame.reason))
                    .unwrap_or_else(|| "close_frame_without_status".to_string());
                return Ok(PersistentWsHealth::Reconnect {
                    reset_reason: "healthcheck_reconnect",
                    detail,
                });
            }
            Some(Ok(other)) => {
                return Err(format!(
                    "unexpected websocket frame during healthcheck: {:?}",
                    other
                ));
            }
            Some(Err(err)) => {
                return Err(format!("healthcheck receive error: {}", err));
            }
            None => {
                return Ok(PersistentWsHealth::Reconnect {
                    reset_reason: "healthcheck_reconnect",
                    detail: "websocket_stream_ended".to_string(),
                });
            }
        }
    }

    Ok(PersistentWsHealth::Reconnect {
        reset_reason: "healthcheck_reconnect",
        detail: format!(
            "healthcheck_ended_without_pong_after_{}ms",
            WEBSOCKET_PERSISTENT_HEALTHCHECK_TIMEOUT_MS
        ),
    })
}

pub(super) fn spawn_persistent_ws_keepalive(
    persistent_ws: Weak<Mutex<Option<PersistentWsState>>>,
    connection_started_at: Instant,
    model: String,
) -> tokio::task::JoinHandle<()> {
    spawn_persistent_ws_keepalive_with_interval(
        persistent_ws,
        connection_started_at,
        model,
        Duration::from_secs(WEBSOCKET_PERSISTENT_KEEPALIVE_INTERVAL_SECS),
    )
}

pub(super) fn spawn_persistent_ws_keepalive_with_interval(
    persistent_ws: Weak<Mutex<Option<PersistentWsState>>>,
    connection_started_at: Instant,
    model: String,
    interval: Duration,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(interval).await;

            let Some(persistent_ws) = persistent_ws.upgrade() else {
                return;
            };
            let mut guard = persistent_ws.lock().await;
            let Some(mut state) = guard.take() else {
                return;
            };
            if state.connected_at != connection_started_at {
                *guard = Some(state);
                return;
            }

            if state.connected_at.elapsed()
                >= Duration::from_secs(WEBSOCKET_PERSISTENT_MAX_AGE_SECS)
            {
                log_openai_stream_lifecycle(
                    jcode_base::logging::LogLevel::Info,
                    "persistent_state_reset",
                    vec![
                        ("model", model.clone()),
                        ("reason", "max_age".to_string()),
                        ("source", "background_keepalive".to_string()),
                    ],
                );
                *guard = None;
                return;
            }

            let response_idle_for = state.last_response_completed_at.elapsed();
            if persistent_ws_idle_requires_reconnect(response_idle_for) {
                jcode_base::logging::info(&format!(
                    "Persistent WS idle for {}s; stopping background keepalive",
                    response_idle_for.as_secs()
                ));
                log_openai_stream_lifecycle(
                    jcode_base::logging::LogLevel::Info,
                    "persistent_state_reset",
                    vec![
                        ("model", model.clone()),
                        ("reason", "idle_reconnect".to_string()),
                        ("source", "background_keepalive".to_string()),
                    ],
                );
                *guard = None;
                return;
            }

            // The Responses endpoint can send its own WebSocket ping while the
            // conversation is idle. A send-only heartbeat does not poll the
            // stream, so it cannot answer that server ping and the connection
            // can still be closed. Run the same payload-correlated round trip
            // used before foreground reuse while holding the state mutex. This
            // keeps one reader at a time and gives server control frames a
            // bounded opportunity to be processed.
            match ensure_persistent_ws_is_healthy(&mut state, false).await {
                Ok(PersistentWsHealth::Healthy) => *guard = Some(state),
                Ok(PersistentWsHealth::Reconnect {
                    reset_reason,
                    detail,
                }) => {
                    jcode_base::logging::info(&format!(
                        "Persistent WS background keepalive requested reconnect: {}",
                        detail
                    ));
                    log_openai_stream_lifecycle(
                        jcode_base::logging::LogLevel::Info,
                        "persistent_state_reset",
                        vec![
                            ("model", model.clone()),
                            ("reason", reset_reason.to_string()),
                            ("source", "background_keepalive".to_string()),
                            ("detail", detail),
                        ],
                    );
                    *guard = None;
                    return;
                }
                Err(error) => {
                    jcode_base::logging::warn(&format!(
                        "Persistent WS background keepalive failed: {}",
                        error
                    ));
                    log_openai_stream_lifecycle(
                        jcode_base::logging::LogLevel::Warn,
                        "persistent_state_reset",
                        vec![
                            ("model", model.clone()),
                            ("reason", "healthcheck_failed".to_string()),
                            ("source", "background_keepalive".to_string()),
                            ("error", error),
                        ],
                    );
                    *guard = None;
                    return;
                }
            }
        }
    })
}

impl OpenAIProvider {
    pub(super) fn clear_persistent_ws_try(&self, reason: &str) {
        self.prewarm.clear();
        if let Ok(mut persistent_ws) = self.persistent_ws.try_lock() {
            if persistent_ws.is_some() {
                jcode_base::logging::info(&format!(
                    "Clearing persistent OpenAI WS state: {}",
                    reason
                ));
            }
            *persistent_ws = None;
        }
    }

    pub(super) async fn clear_persistent_ws(&self, reason: &str) {
        self.prewarm.clear();
        let mut persistent_ws = self.persistent_ws.lock().await;
        if persistent_ws.is_some() {
            jcode_base::logging::info(&format!("Clearing persistent OpenAI WS state: {}", reason));
        }
        *persistent_ws = None;
    }

    fn diagnostic_persistent_ws_summary(&self) -> String {
        match self.persistent_ws.try_lock() {
            Ok(guard) => guard
                .as_ref()
                .map(|state| state.diag_snapshot().log_fields())
                .unwrap_or_else(|| PersistentWsDiagSnapshot::absent().log_fields()),
            Err(_) => "persistent_ws=busy".to_string(),
        }
    }

    pub fn diagnostic_state_summary(&self) -> String {
        let transport_mode = self
            .transport_mode
            .try_read()
            .map(|mode| mode.as_str().to_string())
            .unwrap_or_else(|_| "busy".to_string());
        format!(
            "transport_mode={} websocket_protocol=v2 {}",
            transport_mode,
            self.diagnostic_persistent_ws_summary()
        )
    }
}

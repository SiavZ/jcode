// Purpose: Prepare a v2 socket for static request settings and offer it for immediate compatible adoption.
// Invariants: Never rotate credentials speculatively. Require an unexpired matching job, a consistent response ID and empty generated output.
// Outbound module/file tree:
// crates/jcode-provider-openai-runtime/src/openai_websocket_prewarm.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_websocket_prewarm/tests.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_ws_connect.rs
// ├── crates/jcode-provider-openai-runtime/src/response_endpoints.rs
// ├── crates/jcode-provider-openai-runtime/src/stream_status.rs
// ├── crates/jcode-provider-openai-runtime/src/transport_scope.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: futures [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// └── external: tokio-tungstenite [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openai-runtime/src/openai_websocket_prewarm.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_prewarm_request.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_provider_impl/completion.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_provider_impl/provider.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime/continuation.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime/handshake.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime/stream_runtime_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/cache_affinity.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/cancelled_replay.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/catalog_tiers.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/opaque_recovery.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/persistent_cancellation.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/persistent_terminal.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/socket_identity.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/terminal_recovery.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/websocket_prewarm.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_websocket_prewarm/tests.rs
// ├── crates/jcode-provider-openai-runtime/src/provider_setup.rs
// └── crates/jcode-provider-openai-runtime/src/ws_keepalive.rs

//! Best-effort v2 request prewarming. Only static instructions/tools are sent.
//! A foreground request never waits for warmup: it takes a ready, compatible
//! socket or cancels the speculative work and uses the normal transport path.

use super::*;
use std::sync::Mutex as StdMutex;
use tokio::sync::oneshot;
use tokio_tungstenite::tungstenite::http::Request;

pub(super) const WEBSOCKET_V2_BETA: &str = "responses_websockets=2026-02-06";
const PREWARM_TIMEOUT: Duration = Duration::from_secs(5);
const PREWARM_TTL: Duration = Duration::from_secs(30);

pub(super) fn websocket_request(
    credentials: &CodexCredentials,
    access_token: &str,
    cache_key: Option<&str>,
    model: Option<&str>,
    service_tier: Option<&str>,
) -> Result<Request<()>> {
    let mut request = OpenAIProvider::responses_ws_url(credentials).into_client_request()?;
    let headers = request.headers_mut();
    headers.insert(
        "Authorization",
        HeaderValue::from_str(&format!("Bearer {access_token}"))?,
    );
    headers.insert("Content-Type", HeaderValue::from_static("application/json"));
    headers.insert("OpenAI-Beta", HeaderValue::from_static(WEBSOCKET_V2_BETA));
    if let Some((name, value)) = routing_header(
        OpenAIProvider::is_chatgpt_mode(credentials),
        model,
        service_tier,
    ) {
        headers.insert(name, HeaderValue::from_str(&value)?);
    }
    if OpenAIProvider::is_chatgpt_mode(credentials) {
        headers.insert("originator", HeaderValue::from_static(ORIGINATOR));
        if let Some(cache_key) = cache_key {
            headers.insert("session-id", HeaderValue::from_str(cache_key)?);
        }
        if let Some(account_id) = credentials.account_id.as_ref() {
            headers.insert("chatgpt-account-id", HeaderValue::from_str(account_id)?);
        }
    }
    Ok(request)
}

/// The prepared prefix has no conversation items. Compare every remaining
/// request setting, not just model or item counts, before reusing its ID.
fn prewarm_request(request: &Value) -> Value {
    let mut settings: serde_json::Map<String, Value> = request
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(key, _)| {
            !matches!(
                key.as_str(),
                "input" | "stream" | "background" | "previous_response_id"
            )
        })
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    settings.insert("type".into(), Value::String("response.create".into()));
    settings.insert("input".into(), serde_json::json!([]));
    settings.insert("generate".into(), Value::Bool(false));
    Value::Object(settings)
}

struct PrewarmJob {
    request: Arc<Value>,
    started_at: Instant,
    ready: oneshot::Receiver<PersistentWsState>,
    task: tokio::task::JoinHandle<()>,
}

/// Only public API Ultrafast has a service-tier header. Other tiers omit it.
pub(super) fn service_tier_header(service_tier: Option<&str>) -> Option<&'static str> {
    (service_tier == Some("ultrafast")).then_some("ultrafast")
}

/// Codex OAuth routes by model and tier, while the public API only accepts
/// the Ultrafast opt-in header. Values come from the serialized request.
/// OAuth contract: openai/codex ce0323f2f2d3b25e82806cd555237da3db4e1897,
/// codex-rs/core/src/client.rs, build_routing_hint_header.
pub(super) fn routing_header(
    chatgpt: bool,
    model: Option<&str>,
    service_tier: Option<&str>,
) -> Option<(&'static str, String)> {
    if chatgpt {
        let model = model?;
        let value = match service_tier {
            Some(tier) => format!("model={model};tier={tier}"),
            None => format!("model={model}"),
        };
        HeaderValue::from_str(&value).ok()?;
        Some(("x-codex-routing-hint", value))
    } else {
        service_tier_header(service_tier).map(|tier| ("OpenAI-Service-Tier", tier.to_owned()))
    }
}

pub(super) fn prewarm_identity(
    credentials: &CodexCredentials,
    model: Option<&str>,
    service_tier: Option<&str>,
) -> (String, Option<String>, String, Option<String>) {
    (
        credentials.access_token.clone(),
        credentials.account_id.clone(),
        OpenAIProvider::responses_ws_url(credentials),
        routing_header(
            OpenAIProvider::is_chatgpt_mode(credentials),
            model,
            service_tier,
        )
        .map(|(_, value)| value),
    )
}

impl Drop for PrewarmJob {
    fn drop(&mut self) {
        // Dropping JoinHandle alone would detach a speculative network request.
        self.task.abort();
    }
}

#[derive(Default)]
pub(super) struct PrewarmSlot(StdMutex<Option<PrewarmJob>>);

impl PrewarmSlot {
    #[cfg(test)]
    pub(super) fn is_ready(&self) -> bool {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .is_some_and(|job| !job.ready.is_empty())
    }

    pub(super) fn clear(&self) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).take();
    }

    #[cfg(test)]
    pub(super) fn start(
        self: &Arc<Self>,
        credentials: Arc<RwLock<CodexCredentials>>,
        request: &Value,
    ) {
        self.start_at_endpoint(credentials, request, transport_scope::api_base());
    }

    pub(super) fn start_at_endpoint(
        self: &Arc<Self>,
        credentials: Arc<RwLock<CodexCredentials>>,
        request: &Value,
        api_base: String,
    ) {
        let request = prewarm_request(request);
        let mut guard = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if guard.as_ref().is_some_and(|job| {
            job.request.as_ref() == &request && job.started_at.elapsed() < PREWARM_TTL
        }) {
            return;
        }
        let request = Arc::new(request);
        let (tx, ready) = oneshot::channel();
        let started_at = Instant::now();
        let weak = Arc::downgrade(self);
        let payload = Arc::clone(&request);
        let task = tokio::spawn(transport_scope::with_api_base(api_base, async move {
            let model = openai_request_model(&payload);
            let result = tokio::time::timeout(PREWARM_TIMEOUT, async {
                let creds = credentials.read().await;
                // Speculation is cancellable at any instant. Never rotate an
                // OAuth refresh token here: cancellation after server-side
                // rotation could lose the replacement credentials. Leave
                // refresh to the ordinary foreground authentication path.
                anyhow::ensure!(
                    !creds.access_token.is_empty()
                        && !creds.expires_at.is_some_and(|expires| {
                            expires < chrono::Utc::now().timestamp_millis() + 300_000
                        }),
                    "credentials are not ready for prewarm"
                );
                let handshake = websocket_request(
                    &creds,
                    &creds.access_token,
                    payload.get("prompt_cache_key").and_then(Value::as_str),
                    payload.get("model").and_then(Value::as_str),
                    payload.get("service_tier").and_then(Value::as_str),
                )?;
                let identity = prewarm_identity(
                    &creds,
                    payload.get("model").and_then(Value::as_str),
                    payload.get("service_tier").and_then(Value::as_str),
                );
                drop(creds);
                let (socket, _) = connect_ws(handshake).await?;
                warm_socket(socket, &payload, identity).await
            })
            .await;
            match result {
                Ok(Ok(state)) => {
                    log_openai_stream_lifecycle(
                        jcode_base::logging::LogLevel::Info,
                        "ws_prewarm_ready",
                        vec![
                            ("model", model),
                            ("elapsed_ms", started_at.elapsed().as_millis().to_string()),
                            ("protocol", WEBSOCKET_V2_BETA.to_string()),
                        ],
                    );
                    let _ = tx.send(state);
                }
                _ => {
                    // Warmup is optional. Do not surface its output/errors or
                    // poison the foreground request's transport cooldown.
                    drop(tx);
                    log_openai_stream_lifecycle(
                        jcode_base::logging::LogLevel::Info,
                        "ws_prewarm_unavailable",
                        vec![("model", model)],
                    );
                }
            }
            // Bound idle sockets even if the user never sends the next turn.
            tokio::time::sleep_until((started_at + PREWARM_TTL).into()).await;
            if let Some(slot) = weak.upgrade() {
                let mut guard = slot.0.lock().unwrap_or_else(|e| e.into_inner());
                if guard
                    .as_ref()
                    .is_some_and(|job| job.started_at == started_at)
                {
                    guard.take();
                }
            }
        }));
        *guard = Some(PrewarmJob {
            request,
            started_at,
            ready,
            task,
        });
    }

    pub(super) fn take_ready(
        &self,
        request: &Value,
        credentials: &CodexCredentials,
    ) -> Option<PersistentWsState> {
        let mut job = self.0.lock().unwrap_or_else(|e| e.into_inner()).take()?;
        let compatible = job.request.as_ref() == &prewarm_request(request)
            && job.started_at.elapsed() < PREWARM_TTL;
        let state = compatible
            .then(|| job.ready.try_recv().ok())
            .flatten()
            .filter(|state| {
                state.identity
                    == prewarm_identity(
                        credentials,
                        request.get("model").and_then(Value::as_str),
                        request.get("service_tier").and_then(Value::as_str),
                    )
            });
        log_openai_stream_lifecycle(
            jcode_base::logging::LogLevel::Info,
            if state.is_some() {
                "ws_prewarm_hit"
            } else {
                "ws_prewarm_miss"
            },
            vec![
                ("model", openai_request_model(request)),
                ("compatible", compatible.to_string()),
                ("age_ms", job.started_at.elapsed().as_millis().to_string()),
            ],
        );
        state
    }
}

async fn warm_socket(
    mut socket: openai_ws_connect::OpenAIWs,
    request: &Value,
    identity: (String, Option<String>, String, Option<String>),
) -> Result<PersistentWsState> {
    let connected_at = Instant::now();
    socket
        .send(WsMessage::Text(serde_json::to_string(request)?))
        .await?;
    let mut created_id = None;
    while let Some(message) = socket.next().await {
        match message? {
            WsMessage::Text(text) => {
                let event: Value = serde_json::from_str(&text)?;
                match event.get("type").and_then(Value::as_str) {
                    Some("response.created") => {
                        created_id = event["response"]["id"].as_str().map(str::to_owned);
                    }
                    Some("response.completed") => {
                        let response = &event["response"];
                        anyhow::ensure!(
                            response["status"] == "completed",
                            "warmup did not complete"
                        );
                        anyhow::ensure!(
                            response["output"].as_array().is_some_and(Vec::is_empty),
                            "warmup unexpectedly generated output"
                        );
                        let id = response["id"]
                            .as_str()
                            .filter(|id| !id.is_empty())
                            .context("warmup missing response ID")?;
                        anyhow::ensure!(
                            created_id.as_deref() == Some(id),
                            "warmup response ID mismatch"
                        );
                        return Ok(PersistentWsState {
                            ws_stream: socket,
                            identity,
                            cache_key: request
                                .get("prompt_cache_key")
                                .and_then(Value::as_str)
                                .map(str::to_owned),
                            last_response_id: id.to_owned(),
                            connected_at,
                            last_activity_at: Instant::now(),
                            last_response_completed_at: Instant::now(),
                            // No generated response items exist yet. The first
                            // continuation must send ALL input, including reasoning.
                            message_count: 0,
                            last_input_item_count: 0,
                            last_response_output: Vec::new(),
                            last_input_item_hashes: Vec::new(),
                        });
                    }
                    Some("response.in_progress") => {}
                    _ => anyhow::bail!("unexpected warmup event"),
                }
            }
            WsMessage::Ping(payload) => socket.send(WsMessage::Pong(payload)).await?,
            WsMessage::Pong(_) => {}
            _ => anyhow::bail!("warmup socket closed or sent a non-text event"),
        }
    }
    anyhow::bail!("warmup ended without completion")
}

#[cfg(test)]
mod tests;

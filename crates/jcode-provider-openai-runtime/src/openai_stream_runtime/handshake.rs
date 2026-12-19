// Purpose: Authenticate the fresh WebSocket handshake and serialize the response.create envelope using borrowed request fields.
// Invariants: Check the bearer against the credential snapshot before capturing usage and routing identity. Release the credential lock before dialing.
// Outbound module/file tree:
// crates/jcode-provider-openai-runtime/src/openai_stream_runtime/handshake.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_diagnostics.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_usage_recording.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_websocket_prewarm.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_ws_connect.rs
// ├── crates/jcode-provider-openai-runtime/src/response_endpoints.rs
// ├── crates/jcode-provider-openai-runtime/src/stream_status.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openai-runtime/src/openai_stream_runtime/handshake.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_fresh_ws_wire_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime.rs
// └── crates/jcode-provider-openai-runtime/src/openai_stream_runtime/fresh.rs
use super::*;

// Build only a shallow, sorted view of the wire envelope. The caller retains
// the original request for retries and HTTPS fallback, without cloning input,
// tools, images, or encrypted reasoning. BTreeMap preserves serde_json's sorted
// object-key wire order, including the replacement response.create type.
pub(super) fn serialize_fresh_ws_request(
    object: &serde_json::Map<String, Value>,
) -> serde_json::Result<String> {
    let response_type = Value::String("response.create".to_owned());
    let mut fields = std::collections::BTreeMap::new();
    for (key, value) in object {
        if !matches!(key.as_str(), "stream" | "background" | "type") {
            fields.insert(key.as_str(), value);
        }
    }
    fields.insert("type", &response_type);
    serde_json::to_string(&fields)
}

pub(super) struct FreshConnection {
    pub(super) ws_stream: openai_ws_connect::OpenAIWs,
    pub(super) identity: (String, Option<String>, String, Option<String>),
    pub(super) usage_recorder: OAuthUsageRecorder,
    pub(super) catalog_scope: String,
    pub(super) usage_diag: String,
    pub(super) usage_exhausted: bool,
}

pub(super) async fn connect(
    credentials: &RwLock<CodexCredentials>,
    request: &Value,
    tx: &mpsc::Sender<Result<StreamEvent>>,
    access_token: String,
    request_model_label: &str,
) -> Result<FreshConnection, OpenAIStreamFailure> {
    use jcode_message_types::ConnectionPhase;
    let (usage_diag, usage_exhausted) = serving_account_diag(&*credentials.read().await);
    jcode_base::logging::info(&format!(
        "OpenAI limit diag: opening fresh persistent WS request usage=({usage_diag})"
    ));
    emit_status_detail(tx, "opening websocket").await;
    let creds = credentials.read().await;
    // Account switching can race token refresh. Never combine an old bearer
    // with a new account header or attribute that request to the new account.
    if access_token != creds.access_token {
        return Err(OpenAIStreamFailure::Other(anyhow::anyhow!(
            "OpenAI credentials changed before request, retrying"
        )));
    }
    let usage_recorder = OAuthUsageRecorder::capture(&creds, request);
    let catalog_scope = OpenAIProvider::catalog_scope_for(&creds);
    let ws_request = openai_websocket_prewarm::websocket_request(
        &creds,
        &access_token,
        request.get("prompt_cache_key").and_then(Value::as_str),
        request.get("model").and_then(Value::as_str),
        request.get("service_tier").and_then(Value::as_str),
    )
    .map_err(OpenAIStreamFailure::Other)?;
    let mut identity = openai_websocket_prewarm::prewarm_identity(
        &creds,
        request.get("model").and_then(Value::as_str),
        request.get("service_tier").and_then(Value::as_str),
    );
    log_openai_stream_lifecycle(
        jcode_base::logging::LogLevel::Info,
        "fresh_ws_request_routing_headers",
        routing_header_log_fields(ws_request.headers()),
    );
    identity.0 = access_token;
    drop(creds);

    emit_connection_phase(tx, ConnectionPhase::Connecting).await;
    let connect_start = std::time::Instant::now();

    let connect_result = tokio::time::timeout(
        Duration::from_secs(WEBSOCKET_CONNECT_TIMEOUT_SECS),
        connect_ws(ws_request),
    )
    .await
    .map_err(|_| {
        OpenAIStreamFailure::FallbackToHttps(anyhow::anyhow!(
            "WebSocket connect timed out after {}s",
            WEBSOCKET_CONNECT_TIMEOUT_SECS
        ))
    })?;

    let (ws_stream, _response) = match connect_result {
        Ok((stream, response)) => {
            let connect_ms = connect_start.elapsed().as_millis();
            jcode_base::logging::info(&format!(
                "WebSocket connection established in {}ms (persistent mode)",
                connect_ms
            ));
            let mut fields = vec![
                ("model", request_model_label.to_owned()),
                ("connect_ms", connect_ms.to_string()),
            ];
            // Handshake correlation ids identify the socket provider-side.
            fields.extend(tungstenite_header_fields(&response));
            log_openai_stream_lifecycle(
                jcode_base::logging::LogLevel::Info,
                "fresh_ws_connected",
                fields,
            );
            (stream, response)
        }
        Err(err) if is_ws_upgrade_required(&err) => {
            return Err(OpenAIStreamFailure::FallbackToHttps(anyhow::anyhow!(
                "Falling back from websockets to HTTPS transport"
            )));
        }
        Err(err) => {
            return Err(OpenAIStreamFailure::FallbackToHttps(anyhow::anyhow!(
                "Failed to connect websocket stream: {}",
                err
            )));
        }
    };

    Ok(FreshConnection {
        ws_stream,
        identity,
        usage_recorder,
        catalog_scope,
        usage_diag,
        usage_exhausted,
    })
}

// Purpose: Attribute lifecycle logs to the request model and format HTTP rejection details.
// Invariants: Use unknown for an absent model. Tenant HTTP errors omit the upstream body while retaining status and retry timing.
// Outbound module/file tree:
// crates/jcode-provider-openai-runtime/src/stream_status.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-provider-core/src/retry_after.rs
// ├── external: reqwest [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openai-runtime/src/stream_status.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_prewarm_request.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_provider_impl.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_provider_impl/completion.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_http.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_http/events.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime/continuation.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime/continuation_response.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime/fresh.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime/handshake.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime/replay.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_usage_recording.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_websocket_prewarm.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_ws_cancel_recovery.rs
// └── crates/jcode-provider-openai-runtime/src/ws_keepalive.rs

//! Purpose: Attribute provider lifecycle logs to the request model without exposing credentials.
use super::*;
pub(super) fn log_openai_stream_lifecycle(
    level: jcode_base::logging::LogLevel,
    phase: &str,
    fields: Vec<(&str, String)>,
) {
    let mut owned = vec![
        ("phase".to_string(), phase.to_string()),
        ("provider".to_string(), "openai".to_string()),
    ];
    owned.extend(
        fields
            .into_iter()
            .map(|(key, value)| (key.to_string(), value)),
    );
    jcode_base::logging::event(level, "PROVIDER_STREAM_LIFECYCLE", owned);
}

pub(super) fn openai_request_model(request: &Value) -> String {
    request
        .get("model")
        .and_then(|model| model.as_str())
        .unwrap_or("unknown")
        .to_string()
}

pub(super) fn log_http_error(
    request_model: &str,
    status: StatusCode,
    retry_after: Option<jcode_provider_core::retry_after::RetryAfter>,
    tenant: bool,
    body: &str,
    stream_started_at: Instant,
) {
    log_openai_stream_lifecycle(
        jcode_base::logging::LogLevel::Warn,
        "https_http_error",
        vec![
            ("model", request_model.to_owned()),
            ("status", status.as_u16().to_string()),
            (
                "retry_after_secs",
                retry_after
                    .map(|hint| hint.remaining().as_secs().to_string())
                    .unwrap_or_else(|| "none".to_string()),
            ),
            (
                "body",
                if tenant {
                    "<tenant upstream error body omitted>".to_owned()
                } else {
                    body.to_owned()
                },
            ),
            (
                "elapsed_ms",
                stream_started_at.elapsed().as_millis().to_string(),
            ),
        ],
    );
}

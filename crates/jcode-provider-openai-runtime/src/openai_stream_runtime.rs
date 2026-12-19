// Purpose: Classify pre-response rejections, bind serving account and tier metadata and construct HTTP routing headers.
// Invariants: Recover only an opaque invalid request before response activity. Use the serialized service tier and log only allowlisted routing headers.
// Outbound module/file tree:
// crates/jcode-provider-openai-runtime/src/openai_stream_runtime.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-base/src/usage/accessors.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/opaque_rejection_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_credentials.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_fresh_ws_wire_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_full_replay_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_rate_limit_format.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_http.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime/continuation.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime/continuation_response.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime/fresh.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime/handshake.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime/http_recovery.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime/replay.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime/stream_runtime_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime_model_errors.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_timeout.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_usage_recording.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_websocket_prewarm.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_ws_cancel_recovery.rs
// ├── crates/jcode-provider-openai-runtime/src/stream_status.rs
// ├── crates/jcode-provider-openai/src/websocket_health.rs
// ├── external: reqwest [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio-tungstenite [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openai-runtime/src/openai_stream_runtime.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/opaque_rejection_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_provider_impl/completion.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_http.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime/continuation.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime/continuation_response.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime/fresh.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime/handshake.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime/stream_runtime_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/persistent_terminal.rs
// └── crates/jcode-provider-openai-runtime/src/openai_tests/socket_identity.rs
use super::openai_stream_cancellation::{after_authentication, while_consumer_open};
use super::openai_stream_diagnostics::{
    StreamProgress, add_cache_comparison, reqwest_header_fields, tungstenite_header_fields,
};
use super::*;
use jcode_provider_openai::websocket_health::WebsocketEventClassification;
use std::sync::Mutex as StdMutex;

#[path = "openai_ws_cancel_recovery.rs"]
mod openai_ws_cancel_recovery;
use openai_ws_cancel_recovery::{RecoverableAttempt, RecoveryPhase, has_unanswered_tool_calls};

// Inspect the wire error, not the parser's lossy message. Envelope metadata
// must not hide an otherwise opaque rejection, but substantive details do.
#[cfg(test)]
fn opaque_ws_rejection(text: &str, response_started: &mut bool) -> bool {
    opaque_ws_rejection_event(&WebsocketEventClassification::parse(text), response_started)
}

fn opaque_ws_rejection_event(
    event: &WebsocketEventClassification,
    response_started: &mut bool,
) -> bool {
    let Some(value) = event.value() else {
        return false;
    };
    if value
        .get("type")
        .and_then(Value::as_str)
        .is_some_and(|kind| kind.starts_with("response."))
    {
        *response_started = true;
    }
    let Some(envelope) = value.as_object() else {
        return false;
    };
    let Some(error) = value.get("error").and_then(Value::as_object) else {
        return false;
    };
    let recoverable = !*response_started
        && value["type"] == "error"
        && value.get("response").is_none_or(Value::is_null)
        && envelope.iter().all(|(key, value)| {
            match key.as_str() {
                "type" | "error" | "response" | "sequence_number" | "event_id" | "request_id" => {
                    true
                }
                // WebSocket gateways can include the HTTP-equivalent status.
                // It is transport metadata, not a validation explanation.
                "status" => value.is_null() || value.as_u64() == Some(400),
                _ => false,
            }
        })
        && error.get("type").and_then(Value::as_str) == Some("invalid_request_error")
        && error.get("message").and_then(Value::as_str) == Some("Invalid request")
        && error.iter().all(|(key, value)| match key.as_str() {
            "type" | "message" => true,
            "code" | "param" | "detail" | "details" => {
                value.is_null() || value.as_str() == Some("")
            }
            _ => false,
        });
    if !recoverable
        && error.get("type").and_then(Value::as_str) == Some("invalid_request_error")
        && error.get("message").and_then(Value::as_str) == Some("Invalid request")
    {
        // Log shape only. Error envelopes may contain user content or headers.
        jcode_base::logging::warn(&format!(
            "OpenAI opaque websocket rejection not recovered: response_started={} response_present={} envelope_keys={:?} error_keys={:?} status={:?}",
            *response_started,
            value.get("response").is_some_and(|value| !value.is_null()),
            envelope.keys().collect::<Vec<_>>(),
            error.keys().collect::<Vec<_>>(),
            value.get("status").and_then(Value::as_u64),
        ));
    }
    recoverable
}

#[cfg(test)]
#[path = "opaque_rejection_tests.rs"]
mod opaque_rejection_tests;

/// Usage of the account these credentials authenticate as, plus its label for
/// logs. Unbound sessions keep the credentials they loaded, so the global
/// active login can be a different account with different quota.
pub(super) fn serving_account_usage(
    credentials: &CodexCredentials,
) -> (Option<String>, jcode_base::usage::OpenAIUsageData) {
    let label = match jcode_base::auth::codex::list_accounts() {
        Ok(accounts) => {
            jcode_base::auth::codex::account_label_for_credentials(&accounts, credentials)
        }
        Err(error) => {
            jcode_base::logging::warn(&format!(
                "Cannot attribute OpenAI usage to an account: {error}"
            ));
            None
        }
    };
    let usage = match label.as_deref() {
        Some(label) => jcode_base::usage::get_openai_usage_for_label_sync(label),
        // Not a saved login (legacy single-account file): the active usage is it.
        None => jcode_base::usage::get_openai_usage_sync(),
    };
    (label, usage)
}

/// `account=<label> <usage fields>` for limit diagnostics.
pub(super) fn serving_account_diag(credentials: &CodexCredentials) -> (String, bool) {
    let (label, usage) = serving_account_usage(credentials);
    (
        format!(
            "account={} {}",
            label.as_deref().unwrap_or("unknown"),
            usage.diagnostic_fields()
        ),
        usage.exhausted(),
    )
}

// Bind metadata to the immutable request, not the provider's concurrently mutable
// preference. Both primary parser events and its pending queue pass here.
fn bind_requested_service_tier(event: &mut StreamEvent, request_tier: &Option<String>) {
    if let StreamEvent::ServiceTier { requested, .. } = event {
        *requested = request_tier.clone();
    }
}

#[test]
fn service_tier_metadata_uses_serialized_request_not_later_preference() {
    let request = serde_json::json!({"service_tier": "priority"});
    let requested = request
        .get("service_tier")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let mut event = StreamEvent::ServiceTier {
        tier: "default".into(),
        requested: None,
    };
    bind_requested_service_tier(&mut event, &requested);
    assert!(
        matches!(event, StreamEvent::ServiceTier { requested: Some(ref tier), .. } if tier == "priority")
    );
    // An omitted request field must stay omitted, even if a preference has
    // changed to Ultrafast while the network request was in flight.
    bind_requested_service_tier(&mut event, &None);
    assert!(matches!(
        event,
        StreamEvent::ServiceTier {
            requested: None,
            ..
        }
    ));
}

#[path = "openai_usage_recording.rs"]
mod openai_usage_recording;
use openai_usage_recording::OAuthUsageRecorder;

#[path = "openai_rate_limit_format.rs"]
mod openai_rate_limit_format;
use self::openai_rate_limit_format::format_rate_limit_error;
#[path = "openai_stream_timeout.rs"]
mod openai_stream_timeout;
pub(super) use self::openai_stream_timeout::reasoning_payload;
use self::openai_stream_timeout::{
    effective_https_idle_timeout, effective_ws_completion_timeout_secs, send_websocket_frame,
};

#[path = "openai_credentials.rs"]
mod credentials;
pub(super) use credentials::*;

/// Privacy-safe websocket stall context: correlation id and timing only.
fn ws_stall_diagnostics(
    response_id: Option<&str>,
    started_at: Instant,
    last_activity_at: Instant,
) -> String {
    format!(
        "response_id={} elapsed_ms={} since_last_activity_ms={}",
        response_id.unwrap_or("none"),
        started_at.elapsed().as_millis(),
        last_activity_at.elapsed().as_millis()
    )
}

/// Stream the response from OpenAI API
#[allow(clippy::too_many_arguments)]
fn response_http_request(
    client: &Client,
    url: &str,
    access_token: &str,
    is_chatgpt_mode: bool,
    account_id: Option<&str>,
    cache_key: Option<&str>,
    model: Option<&str>,
    service_tier: Option<&str>,
) -> reqwest::RequestBuilder {
    let mut builder = client
        .post(url)
        .header("Authorization", format!("Bearer {access_token}"));
    if let Some((name, value)) =
        openai_websocket_prewarm::routing_header(is_chatgpt_mode, model, service_tier)
    {
        builder = builder.header(name, value);
    }
    if is_chatgpt_mode {
        builder = builder.header("originator", ORIGINATOR);
        if let Some(key) = cache_key {
            builder = builder.header("session-id", key);
        }
        if let Some(account_id) = account_id {
            builder = builder.header("chatgpt-account-id", account_id);
        }
    }
    if let Some(built) = builder.try_clone().and_then(|builder| builder.build().ok()) {
        log_openai_stream_lifecycle(
            jcode_base::logging::LogLevel::Info,
            "https_request_routing_headers",
            routing_header_log_fields(built.headers()),
        );
    }
    builder
}

fn routing_header_log_fields(headers: &reqwest::header::HeaderMap) -> Vec<(&'static str, String)> {
    [
        ("service_tier_header", "OpenAI-Service-Tier"),
        ("codex_routing_hint", "x-codex-routing-hint"),
    ]
    .into_iter()
    .map(|(field, header)| {
        (
            field,
            headers
                .get(header)
                .and_then(|value| value.to_str().ok())
                .unwrap_or("none")
                .to_owned(),
        )
    })
    .collect()
}

/// Stream the response from OpenAI API
#[path = "openai_stream_http.rs"]
mod http;
pub(super) use http::stream_response_explicit;
mod http_recovery;
pub(super) use http_recovery::{recover_opaque_ws_rejection, stream_response};

mod continuation;
mod continuation_response;
mod fresh;
mod handshake;
mod replay;
pub(super) use continuation::try_persistent_ws_continuation;
pub(super) use fresh::stream_response_websocket_persistent;

pub(super) fn is_ws_upgrade_required(err: &WsError) -> bool {
    match err {
        WsError::Http(response) => response.status() == WEBSOCKET_UPGRADE_REQUIRED_ERROR,
        _ => false,
    }
}

/// Result of trying to continue on a persistent WebSocket connection
pub(super) enum PersistentWsResult {
    OpaqueWsRejection,
    Success,
    /// A terminal API error was forwarded to the consumer. Do not replay it.
    TerminalError,
    NotAvailable,
    Failed(String),
}

#[cfg(test)]
use replay::{persistent_ws_delta_request, persistent_ws_full_replay_request};
#[cfg(test)]
#[path = "openai_full_replay_tests.rs"]
mod full_replay_tests;

#[cfg(test)]
use handshake::serialize_fresh_ws_request;
#[cfg(test)]
#[path = "openai_fresh_ws_wire_tests.rs"]
mod fresh_ws_wire_tests;

#[path = "openai_stream_runtime_model_errors.rs"]
mod model_errors;
pub(super) use model_errors::is_retryable_error;
use model_errors::*;
#[cfg(test)]
#[path = "openai_stream_runtime/stream_runtime_tests.rs"]
mod stream_runtime_tests;

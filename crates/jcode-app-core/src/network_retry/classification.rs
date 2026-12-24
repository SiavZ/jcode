// Purpose: Classify transport interruptions and reject unsafe native tool replay.
// Invariants: Honor terminal hosted errors before network markers and claim each tool identity once.
// Outbound module/file tree:
// crates/jcode-app-core/src/network_retry/classification.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-provider-core/src/attempt_tracker.rs
// ├── crates/jcode-provider-core/src/recovery.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/network_retry/classification.rs
// ├── crates/jcode-app-core/src/network_retry.rs
// ├── crates/jcode-app-core/src/network_retry/tests.rs
// └── crates/jcode-tui/src/tui/app/serverless_recovery.rs
/// True when the provider stream was already established and timed out waiting
/// for the model/upstream to emit the next event, rather than failing due to a
/// local network disconnect.
pub fn is_stream_idle_timeout_message(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    lower.contains("stream read timeout: no data received")
        || lower.contains("timed out waiting for next websocket activity")
        || lower.contains("did not complete within")
}

pub fn classify_network_interruption(error: &(dyn std::error::Error + 'static)) -> Option<String> {
    let mut parts = Vec::new();
    let mut current = Some(error);
    while let Some(err) = current {
        let text = err.to_string().to_ascii_lowercase();
        parts.push(text);
        current = err.source();
    }
    classify_text(&parts.join(" | "))
}

pub fn classify_message(message: &str) -> Option<String> {
    classify_text(&message.to_ascii_lowercase())
}

pub use jcode_provider_core::recovery::{
    HOSTED_NO_REPLAY, HOSTED_RETRIES_EXHAUSTED, INFERENCE_NO_REPLAY, TurnStop as HostedTurnStop,
};

/// The local serverless client has already waited for its own endpoint. Do not
/// let an outer retry or account switch start another wait for the same draft.
pub const SERVERLESS_RECONNECT_EXHAUSTED: &str = "Could not reconnect to the Jcode serverless runtime. Your message was not sent. Retry when connected.";

/// Only for requests made before submitting a turn. A 502 from a turn POST
/// is not evidence that the gateway didn't execute it.
pub(crate) fn transient_gateway_status(code: u16) -> bool {
    matches!(code, 408 | 502 | 503 | 504)
}

pub fn hosted_turn_stop(message: &str) -> Option<HostedTurnStop> {
    jcode_provider_core::recovery::turn_stop(message).or_else(|| {
        message
            .contains(SERVERLESS_RECONNECT_EXHAUSTED)
            .then_some(HostedTurnStop::RetryBudget)
    })
}

/// OpenAI's stream formatter emits `type (code): message` or `code: message`.
/// Match the code, not the provider's prose or an error quoted in another failure.
pub fn is_cyber_policy_error(message: &str) -> bool {
    let message = message.trim();
    let message = message
        .strip_prefix("turn failed (")
        .and_then(|rest| rest.split_once("): turn execution or persistence failed: "))
        .filter(|(status, _)| matches!(*status, "502 Bad Gateway" | "400 Bad Request"))
        .map_or(message, |(_, cause)| cause);
    let message = message.strip_prefix("Stream error: ").unwrap_or(message);
    if matches!(
        message.split(':').next(),
        Some(
            "invalid_request (cyber_policy)"
                | "invalid_request_error (cyber_policy)"
                | "cyber_policy"
        )
    ) {
        return true;
    }
    let body = message
        .strip_prefix("OpenAI API error 400 Bad Request: ")
        .unwrap_or(message);
    body.starts_with('{')
        && serde_json::from_str::<serde_json::Value>(body)
            .is_ok_and(|frame| frame["error"]["code"] == "cyber_policy")
}

/// A receipt belongs to exactly one tool call. Check the batch before any
/// local execution or removal of provider receipts.
pub fn validate_tool_call_ids(calls: &[crate::message::ToolCall]) -> anyhow::Result<()> {
    let mut ids = std::collections::HashSet::with_capacity(calls.len());
    for call in calls {
        anyhow::ensure!(
            !call.id.trim().is_empty() && ids.insert(&call.id),
            "{INFERENCE_NO_REPLAY}: empty or duplicate tool call ID"
        );
    }
    Ok(())
}

/// Callback identities stay claimed for the turn, even after delivery. A
/// dropped bridge cannot authorize local fallback or a repeat side effect.
#[derive(Default)]
pub struct NativeToolRequests(std::collections::HashSet<String>);

impl NativeToolRequests {
    pub fn claim(
        &mut self,
        id: &str,
        sender: Option<crate::provider::NativeToolResultSender>,
    ) -> anyhow::Result<crate::provider::NativeToolResultSender> {
        anyhow::ensure!(
            !id.trim().is_empty() && self.0.insert(id.to_owned()),
            "{INFERENCE_NO_REPLAY}: empty or duplicate native tool request ID"
        );
        sender.filter(|tx| !tx.is_closed()).ok_or_else(|| {
            anyhow::anyhow!("{INFERENCE_NO_REPLAY}: native tool result channel unavailable")
        })
    }
}

pub use jcode_provider_core::attempt_tracker::stream_event_commits_work;

fn classify_text(text: &str) -> Option<String> {
    if hosted_turn_stop(text).is_some() || is_stream_idle_timeout_message(text) {
        return None;
    }

    let non_network_markers = [
        "400 bad request",
        "401 unauthorized",
        "402 payment required",
        "403 forbidden",
        "404 not found",
        "404 not_found_error",
        "429 too many requests",
        "rate_limit",
        "rate limit exceeded",
        "usage_limit_reached",
        "insufficient_quota",
        "invalid_request_error",
        "cyber_policy",
        "context_length_exceeded",
        "context length exceeded",
        "content_policy_violation",
        "permission_denied",
        "invalid x-api-key",
    ];
    if non_network_markers
        .iter()
        .any(|marker| text.contains(marker))
    {
        return None;
    }

    let network_markers = [
        "connection reset",
        "connection aborted",
        "connection refused",
        "broken pipe",
        "network is down",
        "network is unreachable",
        "network unreachable",
        "network dropped connection",
        "software caused connection abort",
        "host is down",
        "no route to host",
        "not connected",
        // TLS-level drops. rustls reports an abrupt close as "peer closed
        // connection without sending TLS close_notify" (its docs URL spells
        // it "unexpected-eof", which the plain "unexpected eof" marker below
        // does not match).
        "close_notify",
        "peer closed connection",
        "tls handshake eof",
        // reqwest/hyper wrap connect-phase failures as "client error
        // (Connect)" and connection-level faults as "connection error: ...".
        "client error (connect)",
        "connection error",
        "dns error",
        "failed to lookup address",
        "temporary failure in name resolution",
        "name or service not known",
        "could not resolve host",
        "couldn't resolve host",
        "host is unreachable",
        "operation timed out",
        "timed out",
        "timeout",
        "error trying to connect",
        "error sending request for url",
        "error sending request",
        "connection closed before message completed",
        "unexpected eof",
        "end of file before message completed",
        // HTTP/2 faults on an established connection. A Wi-Fi roam breaks the
        // multiplexed stream without any timeout or reset wording: "client
        // error (SendRequest): http2 error: stream error received: unspecific
        // protocol error detected".
        "client error (sendrequest)",
        "http2 error",
        "error decoding response body",
        "request or response body error",
        "websocket protocol error",
        "websocket closed",
        "network unstable:",
        // Provider transport-send wrappers where outer Display omits the inner
        // reqwest/hyper cause chain.
        "failed to send antigravity generatecontent request",
        "failed to send openai-compatible chat request",
        "failed to send request to anthropic api",
        "failed to send request to openai api",
        "failed to send request to claude api",
        "failed to send cursor agent request headers",
    ];
    if network_markers.iter().any(|marker| text.contains(marker)) {
        return Some("the network connection appears to have dropped".to_string());
    }
    None
}

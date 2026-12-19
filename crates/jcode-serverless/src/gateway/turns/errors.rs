// Purpose: Map upstream failures to HTTP responses and retain the summary actually served.
// Invariants: Bound and redact error details while preserving structured consent routes and record errors after writing.
// Outbound module/file tree:
// crates/jcode-serverless/src/gateway/turns/errors.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-serverless/src/gateway.rs
// ├── crates/jcode-serverless/src/gateway/metrics.rs
// ├── crates/jcode-serverless/src/gateway/session_usage.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-serverless/src/gateway/turns/errors.rs
// ├── crates/jcode-serverless/src/gateway/turns.rs
// └── crates/jcode-serverless/src/gateway/turns/client_error_body_tests.rs
use crate::gateway::*;

/// Save only the client-facing summary, and only after the response was written.
pub(in crate::gateway) struct TurnErrorSink<'a> {
    pub(in crate::gateway) tenant: &'a str,
    pub(in crate::gateway) session: &'a str,
    pub(in crate::gateway) metrics: &'a StdMutex<GatewayMetrics>,
}
impl TurnErrorSink<'_> {
    pub(in crate::gateway) async fn plain(
        &self,
        stream: &mut TcpStream,
        status: &str,
        message: &str,
    ) -> Result<()> {
        self.send(stream, status, "text/plain", message.as_bytes(), message)
            .await
    }
    pub(in crate::gateway) async fn send(
        &self,
        stream: &mut TcpStream,
        status: &str,
        content_type: &str,
        body: &[u8],
        summary: &str,
    ) -> Result<()> {
        respond(stream, status, content_type, body).await?;
        self.record(status, summary);
        Ok(())
    }
    pub(in crate::gateway) fn record(&self, status: &str, summary: &str) {
        self.metrics
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .session_usage
            .served_error(self.tenant, self.session, status, summary);
    }
}

/// HTTP status for a failed turn execution. Upstream rate-limit and quota
/// failures surface as 429 so clients classify them as rate limits and fail
/// over, instead of a generic 502 that only restores the prompt.
pub(super) fn upstream_failure_status(error: &anyhow::Error) -> &'static str {
    let detail = format!("{error:#}").to_ascii_lowercase();
    if detail.ends_with("selected serverless account is not in the uploaded vault")
        || detail.ends_with("selected serverless account is cooling down")
    {
        return "409 Conflict";
    }
    let has_code = |code: &str| {
        detail.match_indices(code).any(|(start, _)| {
            let bytes = detail.as_bytes();
            let end = start + code.len();
            (start == 0 || !bytes[start - 1].is_ascii_digit())
                && (end == bytes.len() || !bytes[end].is_ascii_digit())
        })
    };
    let rate_or_quota = [
        "too many requests",
        "rate limit",
        "rate_limit",
        "usage limit",
        "usage_limit",
        "quota",
        "credit balance",
    ]
    .iter()
    .any(|needle| detail.contains(needle))
        || has_code("429")
        || has_code("402");
    if rate_or_quota {
        "429 Too Many Requests"
    } else {
        "502 Bad Gateway"
    }
}

/// Build a client-facing error body that carries the upstream cause, with
/// credential-looking tokens redacted and length bounded.
pub(super) fn client_error_body(detail: &str) -> String {
    // This is a typed control message, not upstream error prose. Preserve its
    // JSON first line for the local consent UI rather than whitespace-folding
    // or truncating it. The reason still contains untrusted upstream error
    // prose, so redact and bound that field before serializing the envelope.
    if let Some(mut prompt) = jcode_provider_core::parse_failover_prompt_message(detail) {
        prompt.reason = sanitized_error_detail(&prompt.reason);
        return prompt.to_error_message();
    }

    format!(
        "turn execution or persistence failed: {}",
        sanitized_error_detail(detail)
    )
}

fn sanitized_error_detail(detail: &str) -> String {
    const MAX: usize = 600;
    let redacted: Vec<String> = detail
        .split_whitespace()
        .map(|word| {
            let lower = word.to_ascii_lowercase();
            let looks_secret = lower.starts_with("sk-")
                || lower.starts_with("bearer")
                || lower.contains("api_key=")
                || lower.contains("token=")
                || (word.len() >= 32
                    && word
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)));
            if looks_secret {
                "[redacted]".to_string()
            } else {
                word.to_string()
            }
        })
        .collect();
    let mut detail = redacted.join(" ");
    if detail.len() > MAX {
        let mut cut = MAX;
        while !detail.is_char_boundary(cut) {
            cut -= 1;
        }
        detail.truncate(cut);
        detail.push_str("...");
    }
    detail
}

// Purpose: Classify provider messages and parse explicit retry delays in text or JSON.
// Invariants: A permanent failure or a consent request takes precedence over transient phrases.
// Outbound module/file tree:
// crates/jcode-sdk/src/turn_retry/failure.rs
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-sdk/src/turn_retry/failure.rs
// ├── crates/jcode-sdk/src/sdk_tests/turn_retry.rs
// ├── crates/jcode-sdk/src/sdk_tests/turn_retry/classification.rs
// └── crates/jcode-sdk/src/turn_retry.rs
use std::time::Duration;

use jcode_tool_types::recovery::{model_access_check_failed_lowercase, turn_stop_lowercase};

/// Why a failed turn is or is not worth retrying.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailureKind {
    /// Network drop, timeout, or a provider-side 5xx/overloaded error.
    Transient,
    /// A rate limit, optionally with the server-provided wait.
    RateLimited { retry_after: Option<Duration> },
    /// Deterministic failure: retrying the same request cannot succeed.
    Permanent,
}

/// Longest rate-limit wait worth holding a turn for. Longer windows (usage
/// caps that reset in hours or days) are reported to the user instead.
pub const MAX_RATE_LIMIT_WAIT: Duration = Duration::from_secs(5 * 60);

/// Classify a turn failure message.
///
/// Deterministic markers win over transient ones: "401 Unauthorized ...
/// connection closed" is a credential failure, not a network drop.
pub fn classify_failure(message: &str, retry_after: Option<Duration>) -> FailureKind {
    let lower = message.to_ascii_lowercase();
    // Neither a terminal receipt nor a consent prompt permits a continuation,
    // even when its nested provider error looks transient or has Retry-After.
    if turn_stop_lowercase(&lower).is_some()
        || lower.trim_start().starts_with("[jcode-provider-failover]")
    {
        return FailureKind::Permanent;
    }
    // The access check itself can fail with 403. Only exempt that status,
    // never a separate credential, policy, cancellation or billing failure.
    let access_check_failed = model_access_check_failed_lowercase(&lower);
    if (lower.contains("403 forbidden") && !access_check_failed)
        || PERMANENT_MARKERS
            .iter()
            .any(|marker| lower.contains(marker))
    {
        return FailureKind::Permanent;
    }
    if retry_after.is_some()
        || RATE_LIMIT_MARKERS
            .iter()
            .any(|marker| lower.contains(marker))
        || RATE_LIMIT_CODES
            .iter()
            .any(|code| contains_code(&lower, code))
    {
        return FailureKind::RateLimited {
            retry_after: retry_after.or_else(|| parse_retry_after(&lower)),
        };
    }
    if access_check_failed
        || TRANSIENT_MARKERS
            .iter()
            .any(|marker| lower.contains(marker))
        || TRANSIENT_CODES
            .iter()
            .any(|code| contains_code(&lower, code))
    {
        return FailureKind::Transient;
    }
    FailureKind::Permanent
}

/// Credentials, billing, quota, invalid requests, policy refusals, and
/// failures the runtime handles itself (context overflow is auto-compacted).
const PERMANENT_MARKERS: &[&str] = &[
    // Credentials.
    "unauthorized",
    "status 401",
    "error 401",
    "permission_denied",
    "authentication_error",
    "invalid api key",
    "invalid x-api-key",
    "incorrect api key",
    "api key not valid",
    "token refresh failed",
    "refresh_token_invalidated",
    "invalid_grant",
    "token expired",
    "no refresh token",
    "credentials have been revoked",
    "refresh token has been revoked",
    "refresh token was rejected",
    "refresh token is rejected",
    "refresh token has already been used",
    "refresh token is no longer valid",
    "re-authenticate",
    "please log in again",
    "run /login",
    // Billing and plan limits.
    "insufficient_quota",
    "payment required",
    "billing",
    "credit balance",
    "out of credits",
    "more credits",
    "usage_limit_reached",
    "usage limit",
    "quota exceeded",
    "quota_exceeded",
    // Request shape.
    "400 bad request",
    "invalid_request_error",
    "context length",
    "context_length_exceeded",
    "maximum context length",
    "context limit exceeded",
    "token limit exceeded",
    "request too large",
    "payload too large",
    "string_too_long",
    "string_above_max_length",
    "invalid model",
    "model_not_found",
    "model_not_supported",
    "unsupported model",
    "unsupportedmodel",
    "model does not exist",
    "unsupported parameter",
    "invalid parameter",
    "invalid schema",
    "invalid tool",
    "unsupported_value",
    "unsupported image",
    "unsupported file",
    "file too large",
    "body too large",
    "input too large",
    "does not support the coding plan",
    "coding plan feature",
    "invalid image",
    "image too large",
    // Policy.
    "cyber_policy",
    "content_policy_violation",
    "safety_violation",
    "guardrail",
    // Cancellation.
    "interrupted by user",
    "cancelled",
    "canceled",
];

const RATE_LIMIT_MARKERS: &[&str] = &["rate limit", "rate_limit", "ratelimit", "too many requests"];

/// HTTP statuses matched only as standalone numbers, so a request id such as
/// `req_15030` is not mistaken for a 503.
const RATE_LIMIT_CODES: &[&str] = &["429"];
const TRANSIENT_CODES: &[&str] = &["500", "502", "503", "504", "529"];

fn contains_code(text: &str, code: &str) -> bool {
    text.match_indices(code).any(|(start, _)| {
        let before = text[..start].chars().next_back();
        let after = text[start + code.len()..].chars().next();
        !before.is_some_and(|c| c.is_ascii_alphanumeric())
            && !after.is_some_and(|c| c.is_ascii_alphanumeric())
    })
}

const TRANSIENT_MARKERS: &[&str] = &[
    // Network.
    "connection reset",
    "connection closed",
    "connection refused",
    "connection aborted",
    "connection error",
    "connection lost",
    "broken pipe",
    "network",
    "no route to host",
    "host is down",
    "dns error",
    "failed to lookup address",
    "temporary failure in name resolution",
    "could not resolve host",
    "error trying to connect",
    "client error (connect)",
    "unexpected eof",
    "end of file before message completed",
    "connection closed before message completed",
    "close_notify",
    "peer closed connection",
    "tls handshake eof",
    "incomplete message",
    "error decoding response body",
    "request or response body error",
    "stream ended",
    "stream error",
    "stream closed",
    "stream stalled",
    "no data received",
    // Timeouts.
    "timed out",
    "timeout",
    // Provider side.
    "500 internal server error",
    "internal server error",
    "bad gateway",
    "service unavailable",
    "gateway timeout",
    "overloaded",
    "server_error",
    "server error",
    "api_error",
    "temporarily unavailable",
    "try again",
    // Chinese-language gateways ("service temporarily unavailable").
    "服务暂时不可用",
];

fn parse_retry_after(lower: &str) -> Option<Duration> {
    // Match the exact JSON field, never a sibling such as max_rpm.
    if lower.contains("\"retry_after_seconds\"") {
        return lower.match_indices('{').take(8).find_map(|(idx, _)| {
            // Text before the JSON body can contain a stray brace. A candidate
            // that does not parse is skipped so the next one is tried.
            match serde_json::Deserializer::from_str(&lower[idx..])
                .into_iter::<serde_json::Value>()
                .next()?
            {
                Ok(value) => structured_retry_after(&value),
                Err(_) => None,
            }
        });
    }
    let tail = &lower[lower.find("retry")?..];
    let mut words = tail.split_whitespace().take(8).peekable();
    while let Some(word) = words.next() {
        let digits: String = word.chars().take_while(char::is_ascii_digit).collect();
        if digits.is_empty() {
            continue;
        }
        let Ok(value) = digits.parse::<u64>() else {
            return None;
        };
        let unit = match word[digits.len()..].trim_matches(|c: char| !c.is_ascii_alphabetic()) {
            "" => words.peek().map_or("", |next| {
                next.trim_matches(|c: char| !c.is_ascii_alphabetic())
            }),
            unit => unit,
        };
        let secs = match unit {
            "ms" | "milliseconds" => return Some(Duration::from_millis(value)),
            "m" | "min" | "mins" | "minute" | "minutes" => value.saturating_mul(60),
            "h" | "hr" | "hour" | "hours" => value.saturating_mul(3600),
            "d" | "day" | "days" => value.saturating_mul(86400),
            "" | "s" | "sec" | "secs" | "second" | "seconds" => value,
            _ => return None,
        };
        return (secs > 0).then(|| Duration::from_secs(secs));
    }
    None
}

fn structured_retry_after(value: &serde_json::Value) -> Option<Duration> {
    match value {
        serde_json::Value::Object(map) => map
            .get("retry_after_seconds")
            .and_then(serde_json::Value::as_f64)
            .filter(|seconds| seconds.is_finite() && *seconds > 0.0)
            .map(|seconds| Duration::from_secs(seconds.ceil() as u64))
            .or_else(|| map.values().find_map(structured_retry_after)),
        serde_json::Value::Array(items) => items.iter().find_map(structured_retry_after),
        _ => None,
    }
}

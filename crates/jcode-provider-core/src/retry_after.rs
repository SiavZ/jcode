// Purpose: Parse Retry-After headers and JSON delay hints and carry deadlines on provider errors.
// Invariants: In-request waits are capped at sixty seconds. Raw body seconds remain available to longer-lived scheduling policy.
// Outbound module/file tree:
// crates/jcode-provider-core/src/retry_after.rs
// ├── crates/jcode-provider-core/src/attempt_tracker.rs
// ├── crates/jcode-provider-core/src/retry_after/tests.rs
// ├── external: anyhow [runtime]
// ├── external: httpdate [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-core/src/retry_after.rs
// ├── crates/jcode-app-core/src/serverless_runtime/native_transport.rs
// ├── crates/jcode-app-core/src/serverless_runtime_part_02_tests.rs
// ├── crates/jcode-app-core/src/serverless_runtime_tests.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-core/src/retry_after/tests.rs
// ├── crates/jcode-provider-gemini-runtime/src/http.rs
// ├── crates/jcode-provider-gemini-runtime/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_provider_impl.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_http.rs
// ├── crates/jcode-provider-openai-runtime/src/stream_status.rs
// ├── crates/jcode-provider-openrouter-runtime/src/azure_retry_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_retry_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_sse_stream.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_sse_stream/attempt.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_sse_stream/retry_policy.rs
// └── crates/jcode-tui/src/tui/app/helpers_rate_limit_parse.rs
//! Shared handling for provider `Retry-After` hints.
//!
//! Provider runtimes keep their own retry classification and request logic, but
//! parsing an untrusted server delay and carrying it through an `anyhow::Error`
//! should be consistent. Delays are capped so a malformed or hostile upstream
//! cannot stall a turn indefinitely.

use anyhow::Error;
use reqwest::header::{HeaderMap, RETRY_AFTER};
use std::fmt;
use std::time::{Duration, Instant, SystemTime};

/// Longest server-requested delay a provider retry loop will honor.
pub const MAX_RETRY_AFTER: Duration = Duration::from_secs(60);

/// A burst throttle can recover on the same account. Never wait through a
/// plan or billing limit, or treat unrelated HTTP error prose as a throttle.
pub fn should_retry_recoverable_rate_limit(
    error: &str,
    retry_after: Option<Duration>,
    enabled: bool,
) -> bool {
    if !enabled
        || retry_after.is_some_and(|delay| delay > Duration::from_secs(5))
        || crate::recovery::turn_stop(error).is_some()
        || crate::failover::is_definitive_usage_exhaustion(error)
    {
        return false;
    }
    let lower = error.to_ascii_lowercase();
    if [
        "billing",
        "payment required",
        "credit balance",
        "context_length",
        "context window",
        "context length",
        "quota exceeded",
        "quota_exceeded",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
    {
        return false;
    }
    if let Some(status) = crate::transport::native_http_status(error) {
        return status == 429;
    }
    lower.contains("429 too many requests")
        || lower.contains("rate limit")
        || lower.contains("rate_limit")
}

/// Parse a `Retry-After` header as delta-seconds or an HTTP date.
///
/// Numeric values are parsed with saturation and then capped, so even an
/// arbitrarily long digit string is safe. Invalid values are ignored and let
/// the caller fall back to its normal exponential backoff.
pub fn retry_after(headers: &HeaderMap) -> Option<RetryAfter> {
    retry_after_delay_at(headers, SystemTime::now()).map(RetryAfter::new)
}

/// Parse a bounded retry delay from a provider JSON error body.
///
/// Some providers (e.g. Openference) answer 429 rate limits with the delay
/// only in the JSON body (`"retry_after_seconds": 2`) and no `Retry-After`
/// header. Only that exact numeric field is honored, wherever it is nested:
/// sibling limit fields such as `max_rpm` describe the account rather than
/// the wait, and string values are rejected so a malformed or hostile body
/// cannot stall a turn. Returns the raw delay, not a deadline, so callers
/// that must report the exact server-requested value keep full precision.
pub fn retry_after_body_delay(body: &str) -> Option<Duration> {
    retry_after_body_seconds(body).map(|seconds| Duration::from_secs(seconds).min(MAX_RETRY_AFTER))
}

/// Raw (saturating, uncapped) `retry_after_seconds` from a JSON error body.
///
/// In-request retry loops should use [`retry_after_body_delay`], which caps at
/// [`MAX_RETRY_AFTER`]. Callers that hold a whole turn until the limit clears
/// (the TUI) apply their own, longer clamp.
pub fn retry_after_body_seconds(body: &str) -> Option<u64> {
    let value = serde_json::Deserializer::from_str(body.trim_start())
        .into_iter::<serde_json::Value>()
        .next()?
        .ok()?;
    find_retry_after_seconds(&value)
}

/// Body counterpart of [`retry_after`]: parse a JSON error body for a
/// server-requested delay and wrap it as a monotonic retry hint.
pub fn retry_after_body(body: &str) -> Option<RetryAfter> {
    retry_after_body_delay(body).map(RetryAfter::new)
}

/// Depth-first search for the first numeric, positive `retry_after_seconds`.
fn find_retry_after_seconds(value: &serde_json::Value) -> Option<u64> {
    match value {
        serde_json::Value::Object(map) => map
            .get("retry_after_seconds")
            .and_then(positive_seconds)
            .or_else(|| map.values().find_map(find_retry_after_seconds)),
        serde_json::Value::Array(items) => items.iter().find_map(find_retry_after_seconds),
        _ => None,
    }
}

/// Fractional hints round up: waiting slightly longer than asked never
/// trips the limit again. `as u64` saturates, and the caller caps the
/// result, so an oversized or hostile value stays bounded.
fn positive_seconds(value: &serde_json::Value) -> Option<u64> {
    let seconds = value.as_f64()?;
    (seconds.is_finite() && seconds > 0.0).then(|| seconds.ceil() as u64)
}

fn retry_after_delay_at(headers: &HeaderMap, now: SystemTime) -> Option<Duration> {
    let value = headers.get(RETRY_AFTER)?.to_str().ok()?.trim();
    if value.is_empty() {
        return None;
    }

    if value.bytes().all(|byte| byte.is_ascii_digit()) {
        let max_secs = MAX_RETRY_AFTER.as_secs();
        let seconds = value.bytes().fold(0u64, |seconds, byte| {
            seconds
                .saturating_mul(10)
                .saturating_add(u64::from(byte - b'0'))
                .min(max_secs)
        });
        return Some(Duration::from_secs(seconds));
    }

    let retry_at = httpdate::parse_http_date(value).ok()?;
    Some(
        retry_at
            .duration_since(now)
            .unwrap_or(Duration::ZERO)
            .min(MAX_RETRY_AFTER),
    )
}

/// A bounded server retry hint represented as a monotonic deadline.
#[derive(Clone, Copy, Debug)]
pub struct RetryAfter {
    deadline: Instant,
}

impl RetryAfter {
    /// Construct a bounded hint from a native stream's explicit retry delay.
    pub fn from_duration(delay: Duration) -> Self {
        Self::new(delay.min(MAX_RETRY_AFTER))
    }

    fn new(delay: Duration) -> Self {
        Self {
            deadline: Instant::now() + delay,
        }
    }

    /// A hint for a wait jcode chooses itself (for example from a provider's
    /// body wording), capped like a header value.
    pub fn after(delay: Duration) -> Self {
        Self::new(delay.min(MAX_RETRY_AFTER))
    }

    /// Time still remaining on the hint. Time spent reading and classifying an
    /// error response counts toward the requested wait.
    pub fn remaining(self) -> Duration {
        self.deadline.saturating_duration_since(Instant::now())
    }
}

/// Error wrapper that preserves the provider's user-facing message while
/// carrying a parsed server retry deadline to the outer retry loop.
#[derive(Debug)]
struct RetryAfterError {
    message: String,
    retry_after: RetryAfter,
}

impl fmt::Display for RetryAfterError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for RetryAfterError {}

/// Build an error with an optional server retry hint without changing its
/// display text.
pub fn error_with_retry_after(message: String, retry_after: Option<RetryAfter>) -> Error {
    match retry_after {
        Some(retry_after) => Error::new(RetryAfterError {
            message,
            retry_after,
        }),
        None => Error::msg(message),
    }
}

/// Recover a server retry hint from a provider error, including through anyhow
/// context layers.
pub fn retry_after_from_error(error: &Error) -> Option<Duration> {
    let hint = error
        .chain()
        .find_map(|source| source.downcast_ref::<RetryAfterError>())?;
    crate::recovery::turn_stop(&format!("{error:#}"))
        .is_none()
        .then(|| hint.retry_after.remaining())
}

/// Select the delay before a retry, preferring a validated server hint over
/// the provider's normal jittered exponential backoff.
pub fn retry_delay(attempt: u32, base_ms: u64, server_hint: Option<Duration>) -> Duration {
    server_hint.unwrap_or_else(|| crate::attempt_tracker::retry_backoff_delay(attempt, base_ms))
}

#[cfg(test)]
mod tests;

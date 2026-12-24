// Purpose: Check which provider errors are transient, permanent or rate limited.
// Invariants: Structured retry hints ignore unrelated numeric fields and credential errors are never retried.
// Outbound module/file tree:
// crates/jcode-sdk/src/sdk_tests/turn_retry/classification.rs
// ├── crates/jcode-sdk/src/sdk_tests/turn_retry.rs
// ├── crates/jcode-sdk/src/turn_retry/failure.rs
// └── external: std [test]
use super::*;

#[test]
fn transient_failures_are_retried() {
    for message in [
        "error sending request: connection reset by peer",
        "stream error: peer closed connection without sending TLS close_notify",
        "Request timed out after 180s with no data received",
        "API error 529: {\"type\":\"overloaded_error\"}",
        "HTTP 503 Service Unavailable",
        "HTTP status 500: internal server error",
        "dns error: failed to lookup address information",
    ] {
        assert_eq!(
            classify_failure(message, None),
            FailureKind::Transient,
            "{message}"
        );
    }
}

#[test]
fn deterministic_failures_are_never_retried() {
    for message in [
        "401 Unauthorized: invalid x-api-key",
        "OAuth token refresh failed: invalid_grant. Run /login",
        "insufficient_quota: You exceeded your current quota",
        "You've hit your usage limit. Resets in 3d 4h",
        "400 Bad Request: invalid_request_error: prompt is too long",
        "model_not_found: the model does not exist",
        "Context limit exceeded after 5 compaction retries",
        "turn failed (502 Bad Gateway): turn execution or persistence failed: invalid_request (cyber_policy): rejected",
        "content_policy_violation",
        "Interrupted by user",
        // Unknown failures are not retried: guessing could loop forever.
        "something odd happened",
    ] {
        assert_eq!(
            classify_failure(message, None),
            FailureKind::Permanent,
            "{message}"
        );
    }
}

#[test]
fn temporary_model_access_check_is_retryable_without_overriding_stops() {
    let check = "Unable to verify model access right now. Please retry.";
    let failure = format!("OpenAI API error 403 Forbidden: {check}");
    assert_eq!(classify_failure(check, None), FailureKind::Transient);
    assert_eq!(classify_failure(&failure, None), FailureKind::Transient);
    for message in [
        format!("hosted turn not replayable: {failure}"),
        format!("[jcode-provider-failover]{failure}"),
        format!("401 Unauthorized: {check}"),
        format!("Interrupted by user: {failure}"),
        "403 Forbidden: model access denied. Please try again.".into(),
    ] {
        assert_eq!(
            classify_failure(&message, None),
            FailureKind::Permanent,
            "{message}"
        );
    }
    assert!(matches!(
        classify_failure(&format!("HTTP 429: {check}"), None),
        FailureKind::RateLimited { .. }
    ));
}

#[test]
fn credential_markers_win_over_transient_ones() {
    assert_eq!(
        classify_failure("401 Unauthorized, then connection closed", None),
        FailureKind::Permanent
    );
}

#[test]
fn status_codes_must_stand_alone() {
    assert_eq!(
        classify_failure("failed (request id req_15030x)", None),
        FailureKind::Permanent
    );
    assert_eq!(
        classify_failure("upstream returned 502", None),
        FailureKind::Transient
    );
}

#[test]
fn rate_limits_parse_retry_hints() {
    assert_eq!(
        classify_failure("429 Too Many Requests. Please retry after 20 seconds", None),
        FailureKind::RateLimited {
            retry_after: Some(Duration::from_secs(20))
        }
    );
    assert_eq!(
        classify_failure("rate limit exceeded, retry in 2m", None),
        FailureKind::RateLimited {
            retry_after: Some(Duration::from_secs(120))
        }
    );
    assert_eq!(
        classify_failure("rate_limit_error", Some(Duration::from_secs(7))),
        FailureKind::RateLimited {
            retry_after: Some(Duration::from_secs(7))
        }
    );
}

#[test]
fn structured_rate_limit_hints_ignore_sibling_limits() {
    for (message, seconds) in [
        (
            r#"API error 429: {"max_rpm":1200,"retry_after_seconds":17}"#,
            17,
        ),
        (
            r#"429: {"error":{"retry_after_seconds":2.3}} diagnostics"#,
            3,
        ),
        (r#"429: {"errors":[{"retry_after_seconds":9}]}"#, 9),
    ] {
        assert_eq!(
            classify_failure(message, None),
            FailureKind::RateLimited {
                retry_after: Some(Duration::from_secs(seconds))
            },
            "{message}"
        );
    }
    for value in ["-1", "0", "\"20\"", "null"] {
        let message =
            format!(r#"429: {{"retry_after_seconds":{value},"max_rpm":1200}} retry in 1 second"#);
        assert_eq!(
            classify_failure(&message, None),
            FailureKind::RateLimited { retry_after: None }
        );
    }
}

#[test]
fn failover_consent_and_invalid_requests_override_transient_words() {
    for message in [
        r#"[jcode-provider-failover]{"reason":"503 temporarily unavailable"}"#,
        "unsupported_value: server error for invalid option",
        "invalid tool schema, try again",
        "body too large: network request rejected",
        "refresh token has already been used, connection closed",
        "model does not support the coding plan: 503",
    ] {
        assert_eq!(
            classify_failure(message, None),
            FailureKind::Permanent,
            "{message}"
        );
    }
}

// Purpose: Test parsing, bounding and carrying of provider retry delay hints.
// Invariants: Tests inject the clock or fixed hints and never sleep.
// Outbound module/file tree:
// crates/jcode-provider-core/src/retry_after/tests.rs
// ├── crates/jcode-provider-core/src/retry_after.rs
// ├── external: anyhow [test]
// ├── external: httpdate [test]
// ├── external: reqwest [test]
// └── external: std [test]
use super::*;
use reqwest::header::HeaderValue;

#[test]
fn burst_retry_requires_permission_and_a_short_reset() {
    let burst = "Anthropic API error (429 Too Many Requests): rate_limit_error";
    assert!(should_retry_recoverable_rate_limit(
        burst,
        Some(Duration::from_secs(5)),
        true
    ));
    assert!(should_retry_recoverable_rate_limit(
        "OpenAI API error 429: try again",
        None,
        true
    ));
    assert!(!should_retry_recoverable_rate_limit(burst, None, false));
    assert!(!should_retry_recoverable_rate_limit(
        burst,
        Some(Duration::from_secs(6)),
        true
    ));
    for hard in [
        "usage_limit_reached",
        "quota exhausted",
        "billing",
        "context window exceeded",
        "insufficient_quota",
    ] {
        assert!(!should_retry_recoverable_rate_limit(
            &format!("{burst} {hard}"),
            None,
            true
        ));
    }
    assert!(!should_retry_recoverable_rate_limit(
        "OpenAI API error 400: 429 too many requests",
        None,
        true
    ));
}

#[test]
fn explicit_duration_hints_are_bounded() {
    let hint = RetryAfter::from_duration(Duration::from_secs(u64::MAX));
    assert!(hint.remaining() <= MAX_RETRY_AFTER);
    assert!(hint.remaining() > MAX_RETRY_AFTER - Duration::from_secs(1));
}

fn headers(value: HeaderValue) -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(RETRY_AFTER, value);
    headers
}

#[test]
fn parses_delta_seconds_without_sleeping() {
    assert_eq!(
        retry_after_delay_at(
            &headers(HeaderValue::from_static("7")),
            SystemTime::UNIX_EPOCH,
        ),
        Some(Duration::from_secs(7))
    );
}

#[test]
fn parses_http_date_relative_to_injected_clock() {
    let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
    let retry_at = now + Duration::from_secs(12);
    let value = HeaderValue::from_str(&httpdate::fmt_http_date(retry_at)).unwrap();
    assert_eq!(
        retry_after_delay_at(&headers(value), now),
        Some(Duration::from_secs(12))
    );
}

#[test]
fn past_http_date_requests_no_additional_wait() {
    let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
    let value =
        HeaderValue::from_str(&httpdate::fmt_http_date(now - Duration::from_secs(30))).unwrap();
    assert_eq!(
        retry_after_delay_at(&headers(value), now),
        Some(Duration::ZERO)
    );
}

#[test]
fn far_future_http_date_is_capped() {
    let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
    let value =
        HeaderValue::from_str(&httpdate::fmt_http_date(now + Duration::from_secs(3_600))).unwrap();
    assert_eq!(
        retry_after_delay_at(&headers(value), now),
        Some(MAX_RETRY_AFTER)
    );
}

#[test]
fn malformed_retry_after_is_ignored() {
    assert_eq!(
        retry_after_delay_at(
            &headers(HeaderValue::from_static("not-a-delay")),
            SystemTime::UNIX_EPOCH,
        ),
        None
    );
}

#[test]
fn openference_json_retry_after_seconds_does_not_use_max_rpm() {
    let body = r#"{"error":"Rate limit exceeded. Too many requests per minute.","type":"rate_limit_error","code":"rate_limit_exceeded","retry_after_seconds":2,"max_rpm":25}"#;
    assert_eq!(retry_after_body_delay(body), Some(Duration::from_secs(2)));
}

#[test]
fn body_retry_after_rounds_up_nested_fractional_delays() {
    assert_eq!(
        retry_after_body_delay(r#"{"error":{"retry_after_seconds":2.5}}"#),
        Some(Duration::from_secs(3))
    );
}

#[test]
fn body_retry_after_is_bounded_and_zero_uses_default_backoff() {
    assert_eq!(retry_after_body_delay(r#"{"retry_after_seconds":0}"#), None);
    assert_eq!(
        retry_after_body_delay(r#"{"retry_after_seconds":18446744073709551615}"#),
        Some(MAX_RETRY_AFTER)
    );
}

#[test]
fn invalid_body_retry_hints_are_ignored() {
    for body in [
        r#"{"retry_after_seconds":-1,"max_rpm":25}"#,
        r#"{"retry_after_seconds":null}"#,
        r#"{"retry_after_seconds":true}"#,
        r#"{"retry_after_seconds":"NaN"}"#,
        r#"{"retry_after_seconds":"inf"}"#,
        r#"{"retry_after_seconds":"soon"}"#,
        r#"{"retry_after_seconds":{}}"#,
        r#"{"max_rpm":25}"#,
        r#"{"retry_after_seconds":2"#,
        "null",
        "[]",
    ] {
        assert_eq!(retry_after_body_delay(body), None, "{body}");
    }
}

#[test]
fn body_hint_survives_formatted_diagnostics_and_error_context() {
    let hint = retry_after_body("{\"retry_after_seconds\":2}\nHint: provider is rate limited");
    let error = error_with_retry_after("rate limited".to_string(), hint).context("request failed");
    let remaining = retry_after_from_error(&error).expect("body hint preserved");
    assert!(remaining <= Duration::from_secs(2));
    assert!(remaining > Duration::from_secs(1));
}

#[test]
fn oversized_retry_after_is_capped_even_when_it_overflows_u64() {
    let value = HeaderValue::from_static("999999999999999999999999999999999999999999");
    assert_eq!(
        retry_after_delay_at(&headers(value), SystemTime::UNIX_EPOCH),
        Some(MAX_RETRY_AFTER)
    );
}

/// Openference answers 429 rate limits with the delay only in the JSON
/// body (`retry_after_seconds: 2`, `max_rpm: 25`) and no `Retry-After`
/// header. The exact 2s must survive parsing so bounded holds and retry
/// delays match what the server asked for.
#[test]
fn openference_body_retry_after_seconds_is_parsed_exactly() {
    let body = "{\"error\":\"Rate limit exceeded. Too many requests per minute.\",\"type\":\"rate_limit_error\",\"code\":\"rate_limit_exceeded\",\"retry_after_seconds\":2,\"max_rpm\":25}";
    assert_eq!(retry_after_body_delay(body), Some(Duration::from_secs(2)));
}

#[test]
fn body_retry_after_seconds_is_found_nested_in_error_object() {
    let body = "{\"error\":{\"message\":\"rate limit exceeded\",\"metadata\":{\"retry_after_seconds\":3}}}";
    assert_eq!(retry_after_body_delay(body), Some(Duration::from_secs(3)));
}

#[test]
fn body_string_retry_after_seconds_and_limit_fields_are_ignored() {
    // A string hint and account limit fields must not be mistaken for
    // the wait; a malformed body falls back to the caller's backoff.
    assert_eq!(
        retry_after_body_delay("{\"retry_after_seconds\":\"2\"}"),
        None
    );
    assert_eq!(retry_after_body_delay("{\"max_rpm\":25}"), None);
    assert_eq!(
        retry_after_body_delay("{\"reset\":\"2026-10-03\",\"retry_at\":3600}"),
        None
    );
    assert_eq!(retry_after_body_delay("rate limited"), None);
    assert_eq!(retry_after_body_delay("{\"broken\":"), None);
}

#[test]
fn body_retry_after_seconds_is_bounded() {
    assert_eq!(retry_after_body_delay("{\"retry_after_seconds\":0}"), None);
    assert_eq!(retry_after_body_delay("{\"retry_after_seconds\":-1}"), None);
    assert_eq!(
        retry_after_body_delay("{\"retry_after_seconds\":999999999}"),
        Some(MAX_RETRY_AFTER)
    );
    // Fractional hints round up to whole seconds.
    assert_eq!(
        retry_after_body_delay("{\"retry_after_seconds\":1.2}"),
        Some(Duration::from_secs(2))
    );
}

#[test]
fn body_retry_after_seconds_keeps_long_waits_for_turn_holds() {
    assert_eq!(
        retry_after_body_seconds(r#"{"error":{"retry_after_seconds":3600},"max_rpm":25}"#),
        Some(3600)
    );
    assert_eq!(
        retry_after_body_seconds(r#"{"retry_after_seconds":1e300}"#),
        Some(u64::MAX)
    );
    assert_eq!(retry_after_body_seconds(r#"{"max_rpm":25}"#), None);
}

#[test]
fn error_hint_round_trips_without_changing_message() {
    let error = error_with_retry_after(
        "rate limited".to_string(),
        Some(RetryAfter::new(Duration::from_secs(9))),
    )
    .context("request failed");
    assert_eq!(format!("{error:#}"), "request failed: rate limited");
    let remaining = retry_after_from_error(&error).unwrap();
    assert!(remaining <= Duration::from_secs(9));
    assert!(remaining > Duration::from_secs(8));
}

#[test]
fn server_hint_replaces_backoff_without_sleeping() {
    assert_eq!(
        retry_delay(3, 10_000, Some(Duration::from_secs(4))),
        Duration::from_secs(4)
    );
}

#[test]
fn elapsed_hint_does_not_add_another_wait() {
    let retry_after = RetryAfter {
        deadline: Instant::now() - Duration::from_secs(1),
    };
    let error = error_with_retry_after("rate limited".to_string(), Some(retry_after));
    assert_eq!(retry_after_from_error(&error), Some(Duration::ZERO));
}

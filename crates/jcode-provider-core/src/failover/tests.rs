// Purpose: Distinguish usage, billing, overload, context and policy failures and round-trip switch offers.
// Invariants: Status-like metadata and embedded digits must not trigger account exclusion. Legacy prompts retain a missing route.
// Outbound module/file tree:
// crates/jcode-provider-core/src/failover/tests.rs
// └── crates/jcode-provider-core/src/failover.rs
use super::*;

#[test]
fn temporary_model_access_check_does_not_rotate_or_cool_down_the_account() {
    for message in [
        r#"OpenAI API error 403 Forbidden: {"error":{"message":"Unable to verify model access right now. Please retry."}}"#,
        "turn failed: HTTP 403: Could not verify model access. Try again later.",
    ] {
        assert_eq!(
            classify_failover_error_message(message),
            FailoverDecision::None
        );
    }
    for message in [
        "OpenAI API error 403 Forbidden: Your account does not have access to this model",
        "403 Forbidden: unable to verify credentials, please retry",
        "401 Unauthorized: could not verify model access",
        "403 Forbidden: account suspended, unable to verify model access",
        "429 Too Many Requests: unable to verify model access",
    ] {
        assert_eq!(
            classify_failover_error_message(message),
            FailoverDecision::RetryAndMarkUnavailable
        );
    }
}

#[test]
fn disabled_accounts_trigger_rotation_without_http_status() {
    for message in [
        "account_deactivated: contact support",
        "Your account has been banned",
        "Your account is suspended",
        "account_disabled",
        "account_suspended",
        "account banned",
        "Your organization has been disabled",
    ] {
        assert_eq!(
            classify_failover_error_message(message),
            FailoverDecision::RetryAndMarkUnavailable,
            "{message}"
        );
    }
    for message in [
        "content blocked by safety policy",
        "tool execution disabled",
    ] {
        assert_eq!(
            classify_failover_error_message(message),
            FailoverDecision::None
        );
    }
}

#[test]
fn definitive_exhaustion_excludes_ambiguous_rate_limits() {
    for message in [
        "hosted turn not replayable: selected serverless account has exhausted its usage quota",
        "hosted turn outcome unknown: selected serverless account has exhausted its usage quota",
        "429 rate_limit_error: This request would exceed your account's rate limit. Please try again later.",
        "429 Too Many Requests",
        "quota exceeded",
        "billing error",
        "usage tier limit",
        "rate limit exceeded; retry in 60 seconds",
    ] {
        assert!(!is_definitive_usage_exhaustion(message), "{message}");
    }
    for message in [
        "turn failed (429 Too Many Requests): turn execution or persistence failed: selected serverless account has exhausted its usage quota (retry_after_secs=60)",
        "usage_limit_reached: The usage limit has been reached",
        "You have reached your usage limit",
        "You have reached your weekly limit",
        "OAuth usage exhausted",
        "429 quota exhausted",
        "Individual quota reached. Please upgrade your subscription to increase your limits. Resets in 2h16m14s.",
        "\"reason\": \"QUOTA_EXHAUSTED\"",
        "credits have run out",
        "insufficient_quota",
        "Your credit balance is too low",
    ] {
        assert!(is_definitive_usage_exhaustion(message), "{message}");
    }
}

#[test]
fn shared_http_status_accepts_formatted_and_relayed_codes() {
    for (message, expected) in [
        ("  STATUS:529 upstream busy", 529),
        ("proxy relayed HTTP 529: upstream busy", 529),
        ("HTTP 401: temporarily unavailable", 401),
        ("429 Too Many Requests", 429),
        ("status: 100 Continue", 100),
        ("status: 599 upstream failed", 599),
        (
            "Anthropic API error (500 Internal Server Error): Internal server error",
            500,
        ),
        (
            "Anthropic API error (401 Unauthorized): Internal server error",
            401,
        ),
    ] {
        assert_eq!(
            parse_http_status_message(message),
            Some(expected),
            "{message}"
        );
    }
}

#[test]
fn shared_http_status_ignores_metadata_before_real_status() {
    let message = "endpoint: HTTP 529\n MODEL: status: 503\n auth: HTTP 402\n status: 401 temporarily unavailable";
    assert_eq!(parse_http_status_message(message), Some(401));
}

#[test]
fn shared_http_status_rejects_metadata_and_embedded_codes() {
    for message in [
        "",
        "no status here",
        "endpoint: HTTP 529",
        "model: status: 503",
        "auth: HTTP 401",
        "model529 failed",
        "status: 5290",
        "HTTP 529busy",
        "status: 529_id",
        "mystatus: 529",
        "model_http 529",
        "status: 099",
        "status: 600",
        "status: 99",
        "status: nope",
        "endpoint: http://localhost:529",
        "Anthropic API error (5000 Internal Server Error): failure",
        "Anthropic API error (500busy): failure",
        "endpoint: Anthropic API error (500 Internal Server Error)",
    ] {
        assert_eq!(parse_http_status_message(message), None, "{message}");
    }
}

#[test]
fn anthropic_runtime_status_drives_overload_classification() {
    assert!(is_provider_overload_message(
        "Anthropic API error (500 Internal Server Error): {\"error\":{\"message\":\"Internal server error\"}}"
    ));
    assert!(!is_provider_overload_message(
        "Anthropic API error (401 Unauthorized): temporarily unavailable"
    ));
}

#[test]
fn chinese_gateway_unavailable_is_overload() {
    assert!(is_provider_overload_message(
        "服务暂时不可用。 原因：上游服务、网络链路或代理返回异常响应。 解决方案：请稍后重试。"
    ));
}

#[test]
fn billing_exhausted_detects_402_and_credit_wording() {
    let body = "OpenAI-compatible chat request failed\n  status: 402 Payment Required\n  response: {\"error\":{\"message\":\"Insufficient credits\",\"type\":\"insufficient_quota\",\"code\":402}}";
    assert!(is_billing_exhausted_error_message(body));
    assert!(is_billing_exhausted_error_message(
        "Your credit balance is too low"
    ));
}

#[test]
fn billing_exhausted_skips_usage_window_402_with_reset_time() {
    let body = "status: 402 Payment Required\n  response: {\"error\":\"Request limit exceeded (1500 per 5 hours)\",\"type\":\"insufficient_quota\",\"code\":\"window_quota_exceeded\",\"resets_at\":\"2026-09-24T09:00:00.000Z\"}";
    assert!(!is_billing_exhausted_error_message(body));
}

#[test]
fn billing_exhausted_ignores_reset_words_in_the_endpoint_url() {
    let body = "OpenAI-compatible chat request failed\n  endpoint: http://127.0.0.1:9/v1/chat/completions?reset_at=0&resets_at=1\n  model: glm-5.3\n  status: 402 Payment Required\n  response: {\"error\":{\"message\":\"Insufficient credits\",\"code\":402}}";
    assert!(is_billing_exhausted_error_message(body));
}

#[test]
fn billing_exhausted_ignores_rate_limits_and_embedded_digits() {
    assert!(!is_billing_exhausted_error_message("429 Too Many Requests"));
    assert!(!is_billing_exhausted_error_message("model 4021 failed"));
}

#[test]
fn billing_exhausted_metadata_does_not_override_explicit_http_failure() {
    for message in [
        "request failed\n  model: model-402\n  status: 401 Unauthorized\n  response: invalid API key",
        "request failed\n  endpoint: https://example.test/402\n  status: 500 Internal Server Error\n  response: upstream unavailable",
        "request failed\n  auth: payment required\n  status: 403 Forbidden\n  response: denied",
        "HTTP 401: payment required by an unrelated service",
    ] {
        assert!(!is_billing_exhausted_error_message(message), "{message}");
    }
}

#[test]
fn billing_exhausted_ignores_metadata_without_a_response_section() {
    for message in [
        "request failed\n  model: model-402",
        "request failed\n  endpoint: https://example.test/402",
        "request failed\n  auth: insufficient credit",
    ] {
        assert!(!is_billing_exhausted_error_message(message), "{message}");
    }
    assert!(is_billing_exhausted_error_message(
        "HTTP 402: payment required"
    ));
    assert!(is_billing_exhausted_error_message(
        "response: insufficient_balance"
    ));
}

#[test]
fn failover_prompt_roundtrips_from_error_message() {
    let prompt = ProviderFailoverPrompt {
        from_provider: "claude".to_string(),
        from_label: "Anthropic".to_string(),
        to_provider: "openai".to_string(),
        to_label: "OpenAI".to_string(),
        target_route: Some("openai-oauth@work:gpt-5.4".into()),
        reason: "rate limit".to_string(),
        estimated_input_chars: 1200,
        estimated_input_tokens: 300,
    };

    let parsed = parse_failover_prompt_message(&prompt.to_error_message()).expect("prompt");
    assert_eq!(parsed, prompt);
    assert_eq!(
        classify_failover_error_message(&prompt.to_error_message()),
        FailoverDecision::None
    );
}

#[test]
fn content_policy_rejection_does_not_disable_the_provider() {
    for body in [
        r#"{"error":{"code":"content_policy_violation","message":"Rejected"}}"#,
        "Request blocked by content safety policy",
    ] {
        let error = format!("status: 403 Forbidden\n  response: {body}");
        assert_eq!(
            classify_failover_error_message(&error),
            FailoverDecision::None
        );
    }
    assert_eq!(
        classify_failover_error_message(
            "model: content_policy_violation\n  status: 403 Forbidden\n  response: access denied"
        ),
        FailoverDecision::RetryAndMarkUnavailable
    );
}

#[test]
fn legacy_prompt_without_target_route_requires_manual_selection() {
    let wire = r#"[jcode-provider-failover]{"from_provider":"claude","from_label":"Anthropic","to_provider":"openai","to_label":"OpenAI","reason":"rate limit","estimated_input_chars":1200,"estimated_input_tokens":300}"#;
    let prompt = parse_failover_prompt_message(wire).expect("legacy prompt");
    assert_eq!(prompt.target_route, None);
}

#[test]
fn classifier_marks_rate_limits_unavailable() {
    assert_eq!(
        classify_failover_error_message("429 Too Many Requests"),
        FailoverDecision::RetryAndMarkUnavailable
    );
}

#[test]
fn classifier_marks_usage_limit_unavailable() {
    assert_eq!(
        classify_failover_error_message("usage_limit_reached: The usage limit has been reached"),
        FailoverDecision::RetryAndMarkUnavailable
    );
}

#[test]
fn classifier_marks_cached_refresh_rejection_unavailable() {
    for message in [
        "Claude OAuth refresh token was previously rejected by Anthropic and cannot be refreshed. Run `jcode login --provider claude` to mint a fresh token.",
        "claude refresh token was previously rejected by the provider and cannot be refreshed. Run `jcode login`.",
        "Failed to load credentials: REFRESH TOKEN WAS PREVIOUSLY REJECTED by the provider",
        "OpenAI token refresh failed: refresh_token_reused",
    ] {
        assert_eq!(
            classify_failover_error_message(message),
            FailoverDecision::RetryAndMarkUnavailable,
            "cached permanent refresh rejection must permit account failover: {message}",
        );
    }
    // Generic refresh failures are not evidence of invalid credentials.
    for message in [
        "Claude token refresh failed: 503 Service Unavailable",
        "Claude token refresh failed: connection reset by peer",
        "Claude token refresh failed: request timed out",
    ] {
        assert_eq!(
            classify_failover_error_message(message),
            FailoverDecision::None,
            "transient refresh failure must not poison an account: {message}",
        );
    }
}

#[test]
fn classifier_retries_context_errors_without_marking_unavailable() {
    assert_eq!(
        classify_failover_error_message("context length exceeded"),
        FailoverDecision::RetryNextProvider
    );
}

#[test]
fn classifier_ignores_embedded_status_digits() {
    assert_eq!(
        classify_failover_error_message("model version 4130 failed"),
        FailoverDecision::None
    );
}

/// A client only gets the text of a failed save.
#[test]
fn a_failed_session_save_is_no_account_limit() {
    let quota = "Disk quota exceeded (os error 122)";
    assert!(classify_failover_error_message(quota).should_failover());
    for message in [
        format!("{SESSION_SAVE_FAILED}: {quota}"),
        format!("Could not save the queued messages: {SESSION_SAVE_FAILED}: {quota}"),
    ] {
        let decision = classify_failover_error_message(&message);
        assert_eq!(decision, FailoverDecision::None, "{message}");
    }
}

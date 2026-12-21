// Purpose: Check gateway limits, endpoint errors and connectivity failures with pending input.
// Invariants: Honor retry hints, bound automatic retries and restore input when a gateway hold has no deadline.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/remote_retry_policy.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_04.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

#[test]
fn hosted_terminal_failure_is_not_a_whole_turn_retry_or_poke_off() {
    for marker in [
        crate::network_retry::HOSTED_NO_REPLAY,
        crate::network_retry::HOSTED_RETRIES_EXHAUSTED,
    ] {
        let mut app = create_test_app();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        app.auto_poke_incomplete_todos = true;
        app.auto_poke_default_on = true;
        app.rate_limit_pending_message =
            Some(test_pending_remote_message("original", false, true, 0));
        app.handle_server_event(crate::protocol::ServerEvent::Error {
            id: 11,
            message: format!("turn failed (429 Too Many Requests): turn execution or persistence failed: {marker} connection reset"),
            retry_after_secs: Some(1),
            server_resumes: false,
        }, &mut remote);
        assert!(app.auto_poke_default_on && app.auto_poke_incomplete_todos);
        assert!(app.rate_limit_pending_message.is_none());
        assert!(app.rate_limit_reset.is_none());
        assert!(app.pending_fallback_offer.is_none());
        assert_eq!(app.input, "original");
    }
}

#[test]
fn committed_inference_cannot_start_payload_context_or_account_recovery() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    for reason in [
        "413 Payload Too Large",
        "context_length_exceeded: prompt is too long",
        "429 Too Many Requests",
    ] {
        let mut app = create_test_app();
        let error = format!("{}: {reason}", crate::network_retry::INFERENCE_NO_REPLAY);
        assert!(!is_request_payload_too_large_error(&error));
        assert!(!is_context_limit_error(&error));
        assert!(!app.offer_fallback_after_error(&error));
        app.last_submitted_input = Some("original".into());
        app.queued_messages.push("user follow-up".into());
        app.handle_turn_error(error);
        assert_eq!(app.input, "original");
        assert_eq!(app.queued_messages, ["user follow-up"]);
        assert!(app.pending_provider_failover.is_none());
        assert!(app.pending_fallback_offer.is_none());
        assert!(app.rate_limit_reset.is_none());
    }
}

#[test]
fn hosted_route_rejection_explains_receipt_and_never_replays_the_same_route() {
    for (status, detail, hint) in [
        (
            "409 Conflict",
            "None of the accounts enabled for automatic switching are available. Check /account for usage and reset times, or select an account with /model.",
            "automatic pool",
        ),
        (
            "409 Conflict",
            "selected serverless account is cooling down",
            "temporarily unavailable",
        ),
        (
            "429 Too Many Requests",
            "selected serverless account has exhausted its usage quota",
            "out of quota",
        ),
        (
            "502 Bad Gateway",
            r#"OpenAI API error 400 Bad Request: {"detail":"The model is not supported when using Codex with a ChatGPT account."}"#,
            "cannot use",
        ),
    ] {
        let mut app = create_test_app();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        app.rate_limit_pending_message =
            Some(test_pending_remote_message("original", false, true, 0));
        app.auto_poke_incomplete_todos = true;
        app.handle_server_event(
            crate::protocol::ServerEvent::Error {
                id: 11,
                message: format!(
                    "turn failed ({status}): turn execution or persistence failed: {detail}"
                ),
                retry_after_secs: None,
                server_resumes: false,
            },
            &mut remote,
        );
        assert!(app.rate_limit_pending_message.is_none());
        assert!(app.rate_limit_reset.is_none());
        assert!(!app.auto_poke_incomplete_todos);
        assert!(
            app.display_messages()
                .iter()
                .any(|m| m.content.contains("received your message")
                    && m.content.contains(hint)
                    && m.content.contains("/model")),
            "{detail}"
        );
    }
}

fn gateway_byok_rate_limit_error(status: &str) -> String {
    format!(
        "turn failed ({status}): turn execution or persistence failed: Anthropic BYOK error (429 Too Many Requests): This request would exceed your account's rate limit. Please try again later."
    )
}

#[test]
fn test_gateway_byok_rate_limit_without_hint_pauses_and_restores_input() {
    for status in ["502 Bad Gateway", "429 Too Many Requests"] {
        let mut app = create_test_app();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        app.is_remote = true;
        app.remote_model_options.clear();
        app.current_message_id = Some(11);
        app.is_processing = true;
        app.status = ProcessingStatus::Streaming;
        app.auto_poke_incomplete_todos = true;
        app.auto_poke_default_on = true;
        app.last_submitted_input = Some("please help".to_string());
        app.rate_limit_pending_message =
            Some(test_pending_remote_message("please help", false, true, 0));

        app.handle_server_event(
            crate::protocol::ServerEvent::Error {
                server_resumes: false,
                id: 11,
                message: gateway_byok_rate_limit_error(status),
                retry_after_secs: None,
            },
            &mut remote,
        );

        assert!(!app.is_processing, "{status}");
        assert!(app.rate_limit_pending_message.is_none(), "{status}");
        assert!(app.rate_limit_reset.is_none(), "{status}");
        assert!(!app.auto_poke_incomplete_todos, "{status}");
        assert!(!app.auto_poke_default_on, "{status}");
        assert_eq!(app.input, "please help", "{status}");
        assert!(app.pending_fallback_offer.is_none(), "{status}");
        assert!(
            app.display_messages().iter().any(|m| m
                .content
                .contains("gateway's upstream provider is rate limited")),
            "{status}"
        );
        assert!(
            !app.display_messages()
                .iter()
                .any(|m| m.content.contains("Connection lost")),
            "{status}"
        );
    }
}

#[test]
fn test_gateway_byok_rate_limit_with_retry_hint_keeps_timed_retry() {
    for status in ["502 Bad Gateway", "429 Too Many Requests"] {
        let mut app = create_test_app();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        app.current_message_id = Some(11);
        app.is_processing = true;
        app.auto_poke_incomplete_todos = true;
        app.last_submitted_input = Some("please help".to_string());
        app.rate_limit_pending_message =
            Some(test_pending_remote_message("please help", false, true, 0));
        let before = Instant::now();

        app.handle_server_event(
            crate::protocol::ServerEvent::Error {
                server_resumes: false,
                id: 11,
                message: gateway_byok_rate_limit_error(status),
                retry_after_secs: Some(30),
            },
            &mut remote,
        );

        let pending = app
            .rate_limit_pending_message
            .as_ref()
            .expect("timed retry remains held");
        assert_eq!(pending.retry_attempts, 1, "{status}");
        assert!(
            app.rate_limit_reset.unwrap() >= before + Duration::from_secs(30),
            "{status}"
        );
        assert!(app.auto_poke_incomplete_todos, "{status}");
        assert!(app.input.is_empty(), "{status}");
        assert!(
            !app.display_messages()
                .iter()
                .any(|m| m.content.contains("Connection lost")),
            "{status}"
        );
    }
}

#[test]
fn test_remote_non_retryable_error_gets_short_auto_poke_retry() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    app.auto_poke_incomplete_todos = true;
    app.queued_messages
        .push("You have 1 incomplete todo. Keep working on them.".to_string());
    app.rate_limit_pending_message = Some(test_pending_remote_message(
        "You have 1 incomplete todo. Keep working on them.",
        true,
        true,
        0,
    ));
    app.is_processing = true;
    app.status = ProcessingStatus::Streaming;

    app.handle_server_event(
        crate::protocol::ServerEvent::Error {
            id: 12,
            message: "OpenAI API error 400 Bad Request: {\"error\":{\"message\":\"Invalid 'input[0].encrypted_content': string too long. Expected a string with maximum length 10485760, but got a string with length 11237432 instead.\",\"type\":\"invalid_request_error\",\"code\":\"string_above_max_length\"}}".to_string(),
            retry_after_secs: None,
            server_resumes: false,
        },
        &mut remote,
    );

    assert!(app.auto_poke_incomplete_todos);
    let pending = app
        .rate_limit_pending_message
        .as_ref()
        .expect("deterministic error should get a short retry budget");
    assert_eq!(pending.retry_attempts, 1);
    assert!(app.rate_limit_reset.is_some());
    assert!(
        app.display_messages()
            .iter()
            .any(|m| m.role == "system" && m.content.contains("attempt 1/2"))
    );

    app.handle_server_event(
        crate::protocol::ServerEvent::Error {
            id: 13,
            message: "OpenAI API error 400 Bad Request: {\"error\":{\"type\":\"invalid_request_error\",\"code\":\"string_above_max_length\"}}".to_string(),
            retry_after_secs: None,
            server_resumes: false,
        },
        &mut remote,
    );

    assert!(app.auto_poke_incomplete_todos);
    let pending = app
        .rate_limit_pending_message
        .as_ref()
        .expect("second deterministic error should still get final retry");
    assert_eq!(pending.retry_attempts, 2);
    assert!(
        app.display_messages()
            .iter()
            .any(|m| m.role == "system" && m.content.contains("attempt 2/2"))
    );
}

#[test]
fn test_remote_non_retryable_error_stops_auto_poke_after_short_retry_budget() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    app.auto_poke_incomplete_todos = true;
    app.queued_messages
        .push("You have 1 incomplete todo. Keep working on them.".to_string());
    app.rate_limit_pending_message = Some(test_pending_remote_message(
        "You have 1 incomplete todo. Keep working on them.",
        true,
        true,
        2,
    ));
    app.is_processing = true;
    app.status = ProcessingStatus::Streaming;

    app.handle_server_event(
        crate::protocol::ServerEvent::Error {
            id: 14,
            message: "OpenAI API error 400 Bad Request: {\"error\":{\"type\":\"invalid_request_error\",\"code\":\"string_above_max_length\"}}".to_string(),
            retry_after_secs: None,
            server_resumes: false,
        },
        &mut remote,
    );

    assert!(!app.auto_poke_incomplete_todos);
    assert!(app.queued_messages().is_empty());
    assert!(app.rate_limit_pending_message.is_none());
    assert!(app.rate_limit_reset.is_none());
    assert!(
        app.display_messages()
            .iter()
            .any(|m| m.role == "system" && m.content.contains("we stopped poking"))
    );
}

#[test]
fn test_remote_fatal_model_endpoint_error_fails_fast_without_retry_budget() {
    // Volcengine Ark coding-plan endpoint returning 404 UnsupportedModel can
    // never succeed on resend, so the recovery/reconnect continuation must NOT
    // burn the auto-retry budget on it (#387).
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    app.auto_poke_incomplete_todos = true;
    app.queued_messages
        .push("You have 1 incomplete todo. Keep working on them.".to_string());
    app.rate_limit_pending_message = Some(test_pending_remote_message("continue", true, true, 0));
    app.is_processing = true;
    app.status = ProcessingStatus::Streaming;

    app.handle_server_event(
        crate::protocol::ServerEvent::Error {
            id: 21,
            message: "OpenAI-compatible chat request failed\n  endpoint: https://ark.cn-beijing.volces.com/api/coding/v3/chat/completions\n  model: volcengine:ark-code-latest\n  auth: ARK_API_KEY\n  status: 404 Not Found\n  response: {\"error\":{\"code\":\"UnsupportedModel\",\"message\":\"The requested model does not support the coding plan feature.\"}}".to_string(),
            retry_after_secs: None,
            server_resumes: false,
        },
        &mut remote,
    );

    // No retry scheduled: pending cleared immediately, no backoff timer set.
    assert!(app.rate_limit_pending_message.is_none());
    assert!(app.rate_limit_reset.is_none());
    // Auto-poke is stopped, and an actionable hint is shown.
    assert!(!app.auto_poke_incomplete_todos);
    assert!(
        app.display_messages()
            .iter()
            .any(|m| m.role == "system" && m.content.contains("Not retrying")),
        "expected a fail-fast model/endpoint hint, got: {:?}",
        app.display_messages()
            .iter()
            .map(|m| m.content.clone())
            .collect::<Vec<_>>()
    );
    // It must not have produced a "retrying (attempt N/M)" message.
    assert!(
        !app.display_messages()
            .iter()
            .any(|m| m.content.contains("attempt 1/"))
    );
}

#[test]
fn test_remote_connectivity_error_waits_for_network_with_bounded_retry_budget() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    app.auto_poke_incomplete_todos = true;
    app.queued_messages
        .push("You have 1 incomplete todo. Keep working on them.".to_string());
    app.rate_limit_pending_message = Some(test_pending_remote_message(
        "You have 1 incomplete todo. Keep working on them.",
        true,
        true,
        0,
    ));
    app.is_processing = true;
    app.status = ProcessingStatus::Streaming;

    app.handle_server_event(
        crate::protocol::ServerEvent::Error {
            id: 15,
            message: "Failed to send OpenAI-compatible chat request\n  endpoint: https://api.groq.com/openai/v1/chat/completions\n  model: llama-3.1-8b-instant\n  auth: GROQ_API_KEY\nHint: check network connectivity, DNS/TLS, and that the base URL includes the API version (usually /v1).: error sending request for url (https://api.groq.com/openai/v1/chat/completions): client error (Connect): dns error: failed to lookup address information: Name or service not known".to_string(),
            retry_after_secs: None,
            server_resumes: false,
        },
        &mut remote,
    );

    assert!(app.auto_poke_incomplete_todos);
    assert!(!app.queued_messages().is_empty());
    let pending = app
        .rate_limit_pending_message
        .as_ref()
        .expect("provider failure should be held for bounded network recovery");
    assert_eq!(pending.retry_attempts, 1);
    assert!(app.rate_limit_reset.is_some());
    assert!(matches!(
        app.status,
        ProcessingStatus::WaitingForNetwork { .. }
    ));
    assert_eq!(
        app.status_detail.as_deref(),
        Some("connection failed; waiting before retry")
    );
    assert!(
        app.display_messages()
            .iter()
            .any(|m| m.role == "system" && m.content.contains("Network appears offline"))
    );
    assert!(
        !app.display_messages()
            .iter()
            .any(|m| m.role == "system" && m.content.contains("attempt 1/2"))
    );
}

#[test]
fn test_remote_connectivity_error_without_auto_retry_still_waits_for_network() {
    // Regression: an auto-poke continuation that carries a visible message gets
    // auto_retry=false. A transient DNS failure must still hold the turn for
    // network recovery instead of permanently stopping auto-poke.
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    app.auto_poke_incomplete_todos = true;
    app.queued_messages
        .push("You have 1 incomplete todo. Keep working on them.".to_string());
    app.rate_limit_pending_message = Some(test_pending_remote_message(
        "Continue working on the task.",
        true,
        false,
        0,
    ));
    app.is_processing = true;
    app.status = ProcessingStatus::Streaming;

    app.handle_server_event(
        crate::protocol::ServerEvent::Error {
            id: 16,
            message: "Failed to send request to Anthropic API: error sending request for url (https://api.anthropic.com/v1/messages): client error (Connect): dns error: failed to lookup address information: Name or service not known".to_string(),
            retry_after_secs: None,
            server_resumes: false,
        },
        &mut remote,
    );

    // Auto-poke must stay enabled and queued work preserved.
    assert!(app.auto_poke_incomplete_todos);
    assert!(!app.queued_messages().is_empty());
    let pending = app
        .rate_limit_pending_message
        .as_ref()
        .expect("offline turn should be held for network recovery");
    // Promoted to auto_retry so the tick-based resume re-sends it, with the
    // provider failure consuming one attempt rather than looping forever.
    assert!(pending.auto_retry);
    assert_eq!(pending.retry_attempts, 1);
    assert!(app.rate_limit_reset.is_some());
    assert!(matches!(
        app.status,
        ProcessingStatus::WaitingForNetwork { .. }
    ));
    assert!(
        !app.display_messages()
            .iter()
            .any(|m| m.role == "system" && m.content.contains("we stopped poking"))
    );
}

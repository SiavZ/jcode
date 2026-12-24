// Purpose: Check failed sends, uncertain hosted turns, retry limits and guardrail reroute offers.
// Invariants: Avoid replay after uncertain delivery and offer only an available distinct Opus route with the original payload.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/remote_events_reload_04.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/pending_actions.rs
// ├── crates/jcode-tui/src/tui/app/retry_policy.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/tests/idle_soft_interrupt_cancel.rs
// ├── crates/jcode-tui/src/tui/app/tests/model_changed_fixture.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/connection_header.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/credential_breaker.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/debug_frames.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/external_turns.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/guardrail_reroute.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/login_and_usage.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/remote_debug_commands.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/remote_retry_policy.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/split_requests.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/token_cost.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_04_additional_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_04_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_failover_routes.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/tests/remote_events_reload_04.rs
// ├── crates/jcode-tui/src/tui/app/tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/credential_breaker.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/guardrail_reroute.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/remote_retry_policy.rs
// └── crates/jcode-tui/src/tui/app/tests/serverless_local_resume.rs
#[path = "remote_events_reload_04/debug_frames.rs"]
mod debug_frames;
#[path = "remote_events_reload_04/guardrail_reroute.rs"]
mod guardrail_reroute;

fn test_pending_remote_message(
    content: &str,
    is_system: bool,
    auto_retry: bool,
    retry_attempts: u8,
) -> PendingRemoteMessage {
    PendingRemoteMessage {
        jarvis_voice: false,
        content: content.to_string(),
        images: vec![],
        is_system,
        system_reminder: None,
        auto_retry,
        retry_attempts,
        retry_at: None,
        overload_attempts: 0,
    }
}

#[test]
fn test_remote_error_without_retry_recovers_pending_followups() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    remote.mark_history_loaded();

    app.rate_limit_pending_message = Some(test_pending_remote_message("retry me", false, false, 0));
    app.is_processing = true;
    app.status = ProcessingStatus::Streaming;
    app.current_message_id = Some(10);
    app.interleave_message = Some("unsent interleave".to_string());
    app.pending_soft_interrupts = vec!["acked interleave".to_string()];
    app.pending_soft_interrupt_requests = vec![(88, "acked interleave".to_string())];
    app.queued_messages.push("queued later".to_string());

    app.handle_server_event(
        crate::protocol::ServerEvent::Error {
            id: 10,
            message: "provider failed hard".to_string(),
            retry_after_secs: None,
            server_resumes: false,
        },
        &mut remote,
    );

    assert!(app.rate_limit_pending_message.is_none());
    assert!(app.interleave_message.is_none());
    assert_eq!(
        app.queued_messages(),
        &["unsent interleave", "queued later"]
    );
    assert_eq!(app.pending_soft_interrupts, vec!["acked interleave"]);
    assert_eq!(
        app.pending_soft_interrupt_requests,
        vec![(88, "acked interleave".to_string())]
    );

    rt.block_on(process_followups_with_clear_ack(&mut app, &mut remote));

    assert!(app.pending_soft_interrupts.is_empty());
    assert!(app.pending_soft_interrupt_requests.is_empty());
    assert!(app.queued_messages().is_empty());
    assert!(app.is_processing);
    assert!(matches!(app.status, ProcessingStatus::Sending));

    let last = app
        .display_messages()
        .last()
        .expect("missing error message");
    assert_eq!(last.role, "user");
    assert_eq!(last.content, "queued later");
    assert!(
        app.display_messages()
            .iter()
            .any(|m| m.role == "error" && m.content == "provider failed hard")
    );
}

#[test]
fn test_remote_error_with_retryable_pending_schedules_retry() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    app.rate_limit_pending_message = Some(test_pending_remote_message("retry me", true, true, 0));
    app.is_processing = true;
    app.status = ProcessingStatus::Streaming;

    app.handle_server_event(
        crate::protocol::ServerEvent::Error {
            id: 11,
            message: "provider failed hard".to_string(),
            retry_after_secs: None,
            server_resumes: false,
        },
        &mut remote,
    );

    let pending = app
        .rate_limit_pending_message
        .as_ref()
        .expect("retryable continuation should remain pending");
    assert!(pending.auto_retry);
    assert_eq!(pending.retry_attempts, 1);
    assert!(pending.retry_at.is_some());
    assert!(app.rate_limit_reset.is_some());
    let retry_notice = app
        .display_messages()
        .iter()
        .find(|message| message.title.as_deref() == Some("Connection"))
        .expect("retry should surface a connection status message");
    assert_eq!(retry_notice.role, "system");
    assert!(retry_notice.content.contains("Connection lost - retrying"));
    assert!(
        retry_notice
            .content
            .contains(&format!("attempt 1/{}", App::AUTO_RETRY_MAX_ATTEMPTS))
    );
    assert!(retry_notice.content.contains("Remote request failed"));
}

#[test]
fn hosted_turn_uncertainty_does_not_replay_pending_input() {
    for message in [
        "hosted turn outcome unknown: could not verify original turn result: error sending request for url (https://example.org/sessions/private-id/turns/123/result): client",
        "hosted turn outcome unknown: turn stream interrupted: https://example.org/sessions/private-id",
        "hosted turn outcome unknown: turn stream ended without a result",
        "hosted turn outcome unknown: turn stream interrupted: tool outcome unknown: SDK callback timed out",
        "tool outcome unknown: SDK callback timed out after 120s. HTTP 429",
        "hosted turn outcome unknown: lost submission response",
        "turn failed (409 Conflict): session already has an active turn",
        "turn failed (409 Conflict): session already owned or unavailable",
        "turn failed (409 Conflict): invalid or unavailable handoff",
    ] {
        let mut app = create_test_app();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        app.rate_limit_pending_message =
            Some(test_pending_remote_message("original", true, true, 0));
        let before = app.display_messages().len();
        app.handle_server_event(
            crate::protocol::ServerEvent::Error {
                id: 11,
                message: message.to_string(),
                server_resumes: false,
                retry_after_secs: Some(5),
            },
            &mut remote,
        );
        assert!(app.rate_limit_pending_message.is_none());
        assert!(app.rate_limit_reset.is_none());
        assert!(app.pending_fallback_offer.is_none());
        let messages = app.display_messages();
        let notices = &messages[before..];
        if message.contains("private-id") || message.ends_with("without a result") {
            assert_eq!(notices.len(), 1);
            let text = &notices[0].content;
            assert!(text.contains("Could not confirm"));
            assert!(text.contains("did not resend"));
            assert!(!text.contains("https://") && !text.contains("private-id"));
        } else {
            assert!(notices.iter().any(|m| m.content.contains(message)));
        }
        assert!(
            app.display_messages()
                .iter()
                .any(|m| m.content.contains("Check the session"))
        );
    }
}

#[test]
fn hosted_stop_and_failed_vault_repair_restore_input_without_replay() {
    for message in [
        "turn failed (502 Bad Gateway): turn execution or persistence failed: hosted inference retries exhausted: connection reset by peer",
        "turn failed (409 Conflict): turn execution or persistence failed: turn explicitly cancelled",
        "The selected account is missing from the cloud vault. Check /login.",
        "No AI provider account is signed in on this machine.",
    ] {
        let mut app = create_test_app();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        app.rate_limit_pending_message =
            Some(test_pending_remote_message("original", false, true, 0));
        app.handle_server_event(
            crate::protocol::ServerEvent::Error {
                server_resumes: false,
                id: 11,
                message: message.into(),
                retry_after_secs: None,
            },
            &mut remote,
        );
        assert_eq!(app.input, "original");
        assert!(app.rate_limit_pending_message.is_none());
        assert!(app.rate_limit_reset.is_none());
        assert!(app.pending_fallback_offer.is_none());
    }
}

#[path = "remote_events_reload_04/remote_retry_policy.rs"]
mod remote_retry_policy;

include!("remote_failover_routes.rs");

#[test]
fn test_schedule_pending_remote_retry_respects_retry_limit() {
    let mut app = create_test_app();
    app.rate_limit_pending_message = Some(test_pending_remote_message(
        "retry me",
        true,
        true,
        App::AUTO_RETRY_MAX_ATTEMPTS,
    ));

    assert!(!app.schedule_pending_remote_retry("⚠ failed."));
    assert!(app.rate_limit_pending_message.is_none());
    assert!(app.rate_limit_reset.is_none());
    assert!(
        app.display_messages()
            .iter()
            .any(|m| m.role == "error" && m.content.contains("Auto-retry limit reached"))
    );
}

/// A provider guardrail refusal (e.g. Anthropic stop_reason "refusal") should
/// arm a one-keypress reroute offer to claude-opus-4-8, carrying the refused
/// payload so accepting the offer resends it on the stronger route.
#[test]
fn test_provider_guardrail_event_offers_opus_reroute_with_resend_payload() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    app.is_remote = true;
    app.remote_provider_name = Some("OpenAI".to_string());
    app.remote_provider_model = Some("gpt-5.5".to_string());
    app.remote_model_options = vec![
        openai_oauth_route("gpt-5.5"),
        claude_oauth_route("claude-sonnet-4"),
        claude_oauth_route("claude-opus-4-8"),
    ];
    app.rate_limit_pending_message =
        Some(test_pending_remote_message("please help", false, false, 0));
    app.last_submitted_input = Some("please help".to_string());

    app.handle_server_event(
        crate::protocol::ServerEvent::ProviderGuardrail {
            stop_reason: Some("refusal".to_string()),
            message: "Provider guardrail stopped the response (stop_reason: refusal). The model declined to answer this request.".to_string(),
        },
        &mut remote,
    );

    let offer = app
        .pending_fallback_offer
        .as_ref()
        .expect("guardrail event should arm a reroute offer");
    assert_eq!(offer.selection.model, "claude-opus-4-8");
    assert_eq!(offer.selection.provider_label, "Anthropic");
    let resend = offer
        .remote_resend
        .as_ref()
        .expect("offer should capture the refused payload for resend");
    assert_eq!(resend.content, "please help");
    assert!(
        app.display_messages()
            .iter()
            .any(|m| m.role == "system" && m.content.contains("Reroute available")),
        "reroute offer message should be shown"
    );
    assert!(
        app.display_messages()
            .iter()
            .any(|m| m.role == "system" && m.content.contains("[guardrail]")),
        "guardrail notice itself should still be shown"
    );
}

/// The reroute offer must prefer native Anthropic auth over aggregator routes
/// that also expose claude-opus-4-8.
#[test]
fn test_guardrail_reroute_prefers_native_anthropic_route() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    app.is_remote = true;
    app.remote_provider_name = Some("OpenAI".to_string());
    app.remote_provider_model = Some("gpt-5.5".to_string());
    app.remote_model_options = vec![
        openai_oauth_route("gpt-5.5"),
        crate::provider::ModelRoute {
            catalog_metadata: None,
            model: "claude-opus-4-8".to_string(),
            provider: "OpenRouter".to_string(),
            api_method: "openrouter".to_string(),
            available: true,
            detail: String::new(),
            usage: None,
            cheapness: None,
        },
        claude_oauth_route("claude-opus-4-8"),
    ];

    app.handle_server_event(
        crate::protocol::ServerEvent::ProviderGuardrail {
            stop_reason: Some("refusal".to_string()),
            message: "refused".to_string(),
        },
        &mut remote,
    );

    let offer = app
        .pending_fallback_offer
        .as_ref()
        .expect("guardrail event should arm a reroute offer");
    assert_eq!(offer.selection.provider_label, "Anthropic");
    assert_eq!(offer.selection.api_method, "claude-oauth");
}

/// No reroute offer when the session is already on claude-opus-4-8: there is
/// nothing stronger to hop to, so only the guardrail notice should appear.
#[test]
fn test_guardrail_reroute_not_offered_when_already_on_opus() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    app.is_remote = true;
    app.remote_provider_name = Some("Anthropic".to_string());
    app.remote_provider_model = Some("claude-opus-4-8".to_string());
    app.remote_model_options = vec![
        claude_oauth_route("claude-opus-4-8"),
        claude_oauth_route("claude-sonnet-4"),
    ];

    app.handle_server_event(
        crate::protocol::ServerEvent::ProviderGuardrail {
            stop_reason: Some("refusal".to_string()),
            message: "refused".to_string(),
        },
        &mut remote,
    );

    assert!(
        app.pending_fallback_offer.is_none(),
        "no reroute offer when already on the reroute target"
    );
    assert!(
        app.display_messages()
            .iter()
            .any(|m| m.role == "system" && m.content.contains("[guardrail]")),
        "guardrail notice should still be shown"
    );
}

/// No reroute offer when no claude-opus-4-8 route exists in the catalog.
#[test]
fn test_guardrail_reroute_not_offered_without_opus_route() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    app.is_remote = true;
    app.remote_provider_name = Some("OpenAI".to_string());
    app.remote_provider_model = Some("gpt-5.5".to_string());
    app.remote_model_options = vec![openai_oauth_route("gpt-5.5"), openai_oauth_route("gpt-5.4")];

    app.handle_server_event(
        crate::protocol::ServerEvent::ProviderGuardrail {
            stop_reason: Some("refusal".to_string()),
            message: "refused".to_string(),
        },
        &mut remote,
    );

    assert!(app.pending_fallback_offer.is_none());
}

#[path = "remote_events_reload_04/connection_header.rs"]
mod connection_header;

#[path = "remote_events_reload_04/login_and_usage.rs"]
mod login_and_usage;

#[path = "remote_events_reload_04/token_cost.rs"]
mod token_cost;

#[path = "remote_events_reload_04/remote_debug_commands.rs"]
mod remote_debug_commands;

#[path = "remote_events_reload_04/split_requests.rs"]
mod split_requests;

#[path = "remote_events_reload_04/external_turns.rs"]
mod external_turns;

#[path = "remote_events_reload_04/credential_breaker.rs"]
mod credential_breaker;

#[path = "model_changed_fixture.rs"]
mod model_changed_fixture;
use model_changed_fixture::model_changed_event;

#[path = "remote_events_reload_04_additional_tests.rs"]
mod additional_test_remote_fast_status_tracks_history_tier_including_explicit_off;

include!("remote_events_reload_04_helpers_01.rs");

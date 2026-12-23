// Purpose: Exercise reset command parsing, review, confirmation, cancellation and refresh acknowledgements.
// Invariants: Never redeem on malformed input or let an invalidation reply finish an active turn.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/usage_reset_tests.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/commands_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/completion_navigation.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_helpers.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/usage_reset.rs
// ├── crates/jcode-tui/src/tui/app/usage_reset/state.rs
// ├── crates/jcode-tui/src/tui/app/usage_reset_quota.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/backend/connection_state.rs
// ├── external: anyhow [test]
// └── external: tokio [test]
use super::*;

#[test]
fn usage_reset_parser_claims_malformed_commands() {
    for input in [
        "/reset usage",
        "/reset usage limits gemini",
        "/reset usage limits openai confirm extra",
        "/reset usage limits claude now",
    ] {
        assert_eq!(parse(input), Some(Action::Invalid));
    }
    assert_eq!(parse("/reset"), Some(Action::Prepare(None)));
    assert_eq!(
        parse("/reset usage limits openai"),
        Some(Action::Prepare(Some(Provider::OpenAi)))
    );
    assert_eq!(
        parse("/reset usage limits openai confirm"),
        Some(Action::Confirm(Provider::OpenAi))
    );
    assert_eq!(
        parse("/reset usage limits openai cancel"),
        Some(Action::Cancel(Provider::OpenAi))
    );
    assert_eq!(
        parse("/reset usage limits claude"),
        Some(Action::Prepare(Some(Provider::Claude)))
    );
    assert_eq!(
        parse("/reset usage limits Anthropic confirm"),
        Some(Action::Confirm(Provider::Claude))
    );
    assert_eq!(
        parse("/reset usage limits claude cancel"),
        Some(Action::Cancel(Provider::Claude))
    );
    assert_eq!(parse("/resetting"), None);
}

#[test]
fn claude_confirm_requires_a_claude_review_not_an_openai_one() {
    let mut app = crate::tui::app::tests::create_test_app();
    assert!(app.handle_usage_reset_command("/reset usage limits claude confirm"));
    assert!(app.usage_reset.receiver.is_none());
    let last = &app.display_messages.last().unwrap().content;
    assert!(last.contains("No Claude reset is pending"), "{last}");
    assert!(last.contains("/reset usage limits claude"), "{last}");
}

#[test]
fn unavailable_claude_reset_is_reported_without_pending_state() {
    let mut state = ResetState::<String> {
        provider: Provider::Claude,
        ..Default::default()
    };
    let message = state.finish(Reply::Prepared(Ok(Err(
        "A session-limit reset isn't available right now.".into(),
    ))));
    assert!(state.pending.is_none());
    assert!(message.contains("isn't available"));
    assert!(message.contains("No limits were changed"));
}

#[test]
fn claude_uncertain_result_points_at_the_claude_retry_command() {
    let mut state = ResetState::<String> {
        provider: Provider::Claude,
        pending: Some("pinned".into()),
        ..Default::default()
    };
    let message = state.finish(Reply::Redeemed(Err(anyhow::anyhow!("timeout"))));
    assert_eq!(state.pending.as_deref(), Some("pinned"));
    assert!(
        message.contains("/reset usage limits claude confirm"),
        "{message}"
    );
}

#[test]
fn usage_reset_uncertain_result_preserves_exact_pending_request() {
    let mut state = ResetState::<String> {
        pending: Some("same-account-credit-and-uuid".into()),
        ..Default::default()
    };
    state.finish(Reply::Redeemed(Err(anyhow::anyhow!("timeout"))));
    assert_eq!(
        state.pending.as_deref(),
        Some("same-account-credit-and-uuid")
    );
    state.finish(Reply::Redeemed(Ok("already redeemed".into())));
    assert!(state.pending.is_none());
}

#[test]
fn usage_reset_cancelled_prepare_cannot_restore_pending() {
    let mut state = ResetState::<String> {
        cancelled: true,
        ..Default::default()
    };
    state.finish(Reply::Prepared(Ok(Ok("discarded".into()))));
    assert!(state.pending.is_none());
    assert!(state.receiver.is_none());
}

#[test]
fn usage_reset_confirm_requires_pending_and_malformed_never_dispatches() {
    let mut app = crate::tui::app::tests::create_test_app();
    assert!(app.handle_usage_reset_command("/reset usage limits openai confirm"));
    assert!(app.usage_reset.receiver.is_none());
    assert!(
        app.display_messages
            .last()
            .unwrap()
            .content
            .contains("No OpenAI reset is pending")
    );
    assert!(super::super::commands_dispatch::dispatch_local_command(
        &mut app,
        "/reset usage typo"
    ));
    assert!(app.display_messages.last().unwrap().content.contains(USAGE));
    assert!(!app.is_processing);
}

#[test]
fn usage_reset_in_flight_cancel_keeps_single_worker_and_preserves_input() {
    let mut app = crate::tui::app::tests::create_test_app();
    let (sender, receiver) = oneshot::channel();
    app.usage_reset.receiver = Some(receiver);
    assert!(app.handle_usage_reset_command("/reset usage limits openai confirm"));
    assert!(
        app.display_messages
            .last()
            .unwrap()
            .content
            .contains("already in flight")
    );
    assert!(app.handle_usage_reset_command("/reset usage limits openai cancel"));
    assert!(app.handle_usage_reset_command("/reset usage limits openai"));
    assert!(
        app.display_messages
            .last()
            .unwrap()
            .content
            .contains("already in flight")
    );
    app.input = "unfinished user draft".into();
    sender
        .send(Reply::Prepared(Ok(Err("none".into()))))
        .unwrap();
    assert!(app.poll_usage_reset());
    assert_eq!(app.input, "unfinished user draft");
    assert!(app.usage_reset.pending.is_none());
    assert!(app.usage_reset.receiver.is_none());
}

#[test]
fn usage_reset_refresh_ack_does_not_complete_active_turn() {
    let mut app = crate::tui::app::tests::create_test_app();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let _guard = runtime.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    app.usage_reset
        .invalidate_requests
        .insert(42, Some(std::time::Instant::now()));
    app.usage_reset.invalidate_requests.insert(43, None);
    app.is_processing = true;
    app.usage_report_refreshing = true;
    app.current_message_id = Some(7);
    assert!(app.handle_server_event(crate::protocol::ServerEvent::Done { id: 42 }, &mut remote));
    assert!(app.is_processing);
    assert_eq!(app.current_message_id, Some(7));
    assert!(app.usage_reset.invalidate_requests.contains_key(&43));
    assert!(app.handle_server_event(
        crate::protocol::ServerEvent::Error {
            id: 43,
            message: "cache refresh rejected".into(),
            retry_after_secs: None,
            server_resumes: false,
        },
        &mut remote
    ));
    assert!(app.is_processing);
    assert_eq!(app.current_message_id, Some(7));
    assert!(app.usage_reset.invalidate_requests.is_empty());
}

#[test]
fn usage_reset_registered_with_subcommand_completions() {
    let app = crate::tui::app::tests::create_test_app();
    assert!(App::command_accepts_args("/reset"));
    let suggestions = app.get_suggestions_for("/reset usage limits openai ");
    assert!(
        suggestions
            .iter()
            .any(|(command, _)| command.ends_with(" confirm"))
    );
    assert!(
        suggestions
            .iter()
            .any(|(command, _)| command.ends_with(" cancel"))
    );
}

#[test]
fn usage_reset_palette_command_opens_read_only_review() {
    let mut app = crate::tui::app::tests::create_test_app();
    app.input = "/rese".into();
    assert!(app.accept_selected_command_suggestion());
    assert_eq!(app.input, "/reset");
    assert!(!app.accept_selected_command_suggestion());
    assert_eq!(parse(&app.input), Some(Action::Prepare(None)));
    // Without a runtime this exercises dispatch without any network I/O.
    assert!(super::super::commands_dispatch::dispatch_local_command(
        &mut app, "/reset"
    ));
    assert!(
        app.display_messages
            .last()
            .unwrap()
            .content
            .contains("active async runtime")
    );
    assert!(app.usage_reset.receiver.is_none());
    assert!(!app.usage_reset.redeeming);
}

#[test]
fn usage_reset_enter_preserves_review_with_trailing_whitespace() {
    let mut app = crate::tui::app::tests::create_test_app();
    for input in ["/reset usage limits openai", "/reset usage limits openai "] {
        app.input = input.into();
        assert!(!app.accept_selected_command_suggestion());
        assert_eq!(
            parse(&app.input),
            Some(Action::Prepare(Some(Provider::OpenAi)))
        );
    }
}

#[test]
fn usage_reset_quota_refresh_excludes_transient_rate_limits() {
    assert!(is_hard_openai_quota_error("usage_limit_reached"));
    assert!(is_hard_openai_quota_error("INSUFFICIENT_QUOTA"));
    assert!(is_hard_openai_quota_error(
        "Rate limited: The usage limit has been reached. Plan: team. Resets in 30d 4h 29m (2026-08-21 04:31 UTC)."
    ));
    assert!(is_hard_openai_quota_error("You’ve hit your usage limit"));
    assert!(!is_hard_openai_quota_error(
        "Rate limited: Too many requests. Resets in 1m."
    ));
    assert!(!is_hard_openai_quota_error("429 too many requests"));
    assert!(!is_hard_openai_quota_error("tokens per minute rate limit"));
    assert!(!is_hard_openai_quota_error("TPM quota exceeded"));
}

#[test]
fn usage_reset_cannot_cancel_already_submitted_redemption() {
    let mut app = crate::tui::app::tests::create_test_app();
    let (_sender, receiver) = oneshot::channel();
    app.usage_reset.receiver = Some(receiver);
    app.usage_reset.redeeming = true;
    app.handle_usage_reset_command("/reset usage limits openai cancel");
    assert!(!app.usage_reset.cancelled);
    assert!(app.usage_reset.receiver.is_some());
    assert!(
        app.display_messages
            .last()
            .unwrap()
            .content
            .contains("cannot be cancelled")
    );
}

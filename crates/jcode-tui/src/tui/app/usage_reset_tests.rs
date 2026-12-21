// Purpose: Exercise parsing, confirmation, cancellation, quota feedback and server acknowledgement.
// Invariants: Never redeem on malformed input or let an invalidation reply finish an active turn.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/usage_reset_tests.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-provider-core/src/credentials.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/commands_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/completion_navigation.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/input/reasoning_region.rs
// ├── crates/jcode-tui/src/tui/app/remote.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_helpers.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_identity.rs
// ├── crates/jcode-tui/src/tui/app/usage_reset.rs
// ├── crates/jcode-tui/src/tui/app/usage_reset_quota.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/backend/connection_state.rs
// ├── crates/jcode-tui/src/tui/info_widget_selection.rs
// ├── external: anyhow [test]
// ├── external: serde_json [test]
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

fn openai_oauth_app() -> App {
    let mut app = crate::tui::app::tests::create_test_app();
    app.is_remote = true;
    app.remote_provider_name = Some("OpenAI".into());
    app.remote_provider_model = Some("gpt-5.4".into());
    app.remote_resolved_credential = Some(jcode_provider_core::ResolvedCredential::Oauth);
    app
}

fn finish_openai_reset(app: &mut App, account: Option<&str>) {
    let (sender, receiver) = oneshot::channel();
    app.usage_reset.receiver = Some(receiver);
    app.usage_reset.redeeming = true;
    app.usage_reset.redeem_account = account.map(str::to_owned);
    sender
        .send(Reply::Redeemed(Ok("Reset complete".into())))
        .unwrap();
    assert!(app.poll_usage_reset());
}

fn report(name: &str, key: Option<&str>) -> crate::usage::ProviderUsage {
    crate::usage::ProviderUsage {
        provider_name: name.into(),
        oauth_source_key: key.map(str::to_owned),
        ..Default::default()
    }
}

fn usage_titles(app: &App) -> Vec<&str> {
    app.display_messages
        .iter()
        .filter(|m| m.role == "usage")
        .filter_map(|m| m.title.as_deref())
        .collect()
}

#[test]
fn usage_reset_shows_only_the_pinned_login_until_manual_usage() {
    use super::super::commands::handle_usage_command;

    let mut app = openai_oauth_app();
    finish_openai_reset(&mut app, Some("work"));
    assert_eq!(
        app.usage_reset.invalidate_account,
        Some((Provider::OpenAi, Some("work".into())))
    );

    let mut reports = vec![
        report("OpenAI API key", None),
        report("OpenAI - a***z@example.com ✦", Some("openai:oauth:work-2")),
        report("Cursor", None),
        report("Anthropic (Claude)", Some("claude:oauth:work")),
    ];
    app.handle_usage_report_progress(crate::usage::ProviderUsageProgress {
        results: reports.clone(),
        from_cache: true,
        ..Default::default()
    });
    assert_eq!(usage_titles(&app), ["Usage"]);
    let loading = app.display_messages.last().unwrap();
    assert!(loading.content.starts_with("*busy"));
    assert_eq!(app.status_notice.as_ref().unwrap().0, "Usage → refreshing");

    let name = "OpenAI - a***z@example.com";
    reports.push(report(name, Some("openai:oauth:work")));
    app.handle_usage_report_progress(crate::usage::ProviderUsageProgress {
        results: reports.clone(),
        ..Default::default()
    });
    assert_eq!(usage_titles(&app), [name]);
    app.handle_usage_report(reports.clone());
    assert_eq!(usage_titles(&app), [name]);

    // Supply reports ourselves rather than launching live probes.
    app.usage_report_refreshing = true;
    assert!(handle_usage_command(&mut app, "/usage cursor"));
    app.handle_usage_report(reports.clone());
    assert_eq!(usage_titles(&app), ["Cursor"]);
    app.usage_report_refreshing = true;
    assert!(handle_usage_command(&mut app, "/usage"));
    app.handle_usage_report(reports.clone());
    assert_eq!(usage_titles(&app).len(), reports.len());
}

#[test]
fn usage_reset_default_login_never_falls_back_to_another_account() {
    let mut app = crate::tui::app::tests::create_test_app();
    app.usage_provider_filter = Some("cursor".into());
    finish_openai_reset(&mut app, None);
    let other = report("OpenAI - other", Some("openai:oauth:other"));
    app.handle_usage_report(vec![other.clone(), report("OpenAI API key", None)]);
    assert_eq!(usage_titles(&app), ["Usage"]);
    let missing = app.display_messages.last().unwrap();
    assert!(missing.content.starts_with("*none"));
    assert_eq!(app.status_notice.as_ref().unwrap().0, "Usage → unavailable");

    let name = "OpenAI (ChatGPT)";
    app.handle_usage_report(vec![other, report(name, Some("openai:oauth:default"))]);
    assert_eq!(usage_titles(&app), [name]);
    assert_eq!(app.status_notice.as_ref().unwrap().0, "Usage → updated");
}

#[test]
fn usage_reset_late_report_does_not_restore_a_cleared_card() {
    let mut app = openai_oauth_app();
    finish_openai_reset(&mut app, Some("work"));
    app.clear_display_messages();
    app.handle_usage_report(vec![report("OpenAI - work", Some("openai:oauth:work"))]);
    assert!(usage_titles(&app).is_empty());
}

#[test]
fn quota_rejection_overrides_widget_even_without_runtime_or_usage_snapshot() {
    let mut app = openai_oauth_app();
    app.refresh_openai_usage_after_quota_error("usage_limit_reached");
    assert!(app.usage_reset.openai_quota_rejected);
    let data = app.info_widget_data();
    let usage = data.usage_info.as_ref().unwrap();
    assert!(usage.limit_reached);
    assert!(data.has_data_for(crate::tui::info_widget::WidgetKind::UsageLimits));
    assert!(app.usage_reset.quota_refresh.is_none());
}

#[test]
fn transient_rate_limit_and_api_key_quota_do_not_block_subscription_widget() {
    let mut app = openai_oauth_app();
    app.refresh_openai_usage_after_quota_error("429 too many requests");
    assert!(!app.usage_reset.openai_quota_rejected);
    app.remote_resolved_credential = Some(jcode_provider_core::ResolvedCredential::ApiKey);
    app.refresh_openai_usage_after_quota_error("insufficient_quota");
    assert!(!app.usage_reset.openai_quota_rejected);
    assert!(!app.info_widget_data().usage_info.unwrap().limit_reached);
}

#[test]
fn successful_answer_clears_observed_quota_rejection() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let _guard = runtime.enter();
    let mut app = openai_oauth_app();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    app.refresh_openai_usage_after_quota_error("usage_limit_reached");
    app.append_streaming_text("Synthetic status text");
    assert!(app.usage_reset.openai_quota_rejected);
    app.handle_server_event(
        crate::protocol::ServerEvent::TextDelta {
            text: "Request now succeeds".into(),
        },
        &mut remote,
    );
    assert!(!app.usage_reset.openai_quota_rejected);
    assert!(!app.info_widget_data().usage_info.unwrap().limit_reached);
}

#[test]
fn remote_widget_without_selected_identity_does_not_borrow_global_quota() {
    let app = openai_oauth_app();
    assert!(app.openai_widget_account_email().is_none());
    let usage = app.info_widget_data().usage_info.unwrap();
    assert!(!usage.available);
    assert!(usage.primary_limit_label.is_none());
    assert!(usage.secondary_limit_label.is_none());
}

#[test]
fn quota_rejection_survives_route_replay_and_failed_switch_but_not_new_route() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let _guard = runtime.enter();
    let mut app = openai_oauth_app();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    app.refresh_openai_usage_after_quota_error("usage_limit_reached");
    for (model, error, rejected) in [
        ("gpt-5.4", None, true),
        ("gpt-5.5", Some("switch failed"), true),
        ("gpt-5.5", None, false),
    ] {
        app.handle_server_event(
            crate::protocol::ServerEvent::ModelChanged {
                route_selection: None,
                id: 0,
                model: model.into(),
                provider_name: Some("OpenAI".into()),
                error: error.map(str::to_string),
                provider_oauth_email: None,
                provider_oauth_account_label: None,
                resolved_credential: Some(jcode_provider_core::ResolvedCredential::Oauth),
                reasoning_effort: None,
                context_window: None,
            },
            &mut remote,
        );
        assert_eq!(app.usage_reset.openai_quota_rejected, rejected);
    }
}

#[test]
fn redeemed_claude_reset_invalidates_daemon_claude_state_for_pinned_account() {
    use tokio::io::{AsyncBufReadExt, BufReader};
    let mut app = crate::tui::app::tests::create_test_app();
    app.is_remote = true;
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        let peer = remote.take_dummy_peer().unwrap();
        let (reader, _writer) = peer.into_split();
        let mut reader = BufReader::new(reader);

        // Simulate a confirmed Claude claim pinned to a stored login.
        let (sender, receiver) = oneshot::channel();
        app.usage_reset.provider = Provider::Claude;
        app.usage_reset.receiver = Some(receiver);
        app.usage_reset.redeeming = true;
        app.usage_reset.redeem_account = Some("work".into());
        sender
            .send(Reply::Redeemed(Ok("Claude session limit reset.".into())))
            .unwrap();

        crate::tui::app::remote::handle_tick(&mut app, &mut remote).await;
        assert!(app.usage_reset.invalidate_account.is_none());
        let mut line = String::new();
        tokio::time::timeout(
            std::time::Duration::from_secs(1),
            reader.read_line(&mut line),
        )
        .await
        .expect("invalidation request sent")
        .unwrap();
        let value: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(value["type"], "invalidate_anthropic_usage", "{line}");
        assert_eq!(value["account_label"], "work");
        let id = value["id"].as_u64().unwrap();
        assert!(app.usage_reset.invalidate_requests.contains_key(&id));

        // The daemon acknowledgement refreshes usage and never ends a turn.
        app.is_processing = true;
        assert!(app.handle_server_event(crate::protocol::ServerEvent::Done { id }, &mut remote));
        assert!(app.is_processing);
        assert!(app.usage_reset.invalidate_requests.is_empty());
        assert!(app.usage_reset.refresh_usage);
        app.handle_usage_report(vec![
            report("OpenAI", Some("openai:oauth:work")),
            report("Claude", Some("claude:oauth:work")),
        ]);
        assert_eq!(usage_titles(&app), ["Claude"]);
    });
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

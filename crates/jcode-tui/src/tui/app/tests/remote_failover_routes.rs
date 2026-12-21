// Purpose: Exercise exact OAuth routes, immediate switches, countdowns and exhausted retry pools.
// Invariants: Count distinct attempts, ignore premature confirmations and reset the budget for new user input.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/remote_failover_routes.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-provider-core/src/credentials.rs
// ├── crates/jcode-provider-core/src/failover.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/input/submission.rs
// ├── crates/jcode-tui/src/tui/app/model_context_countdown.rs
// ├── crates/jcode-tui/src/tui/app/model_context_fallback_recovery.rs
// ├── crates/jcode-tui/src/tui/app/pending_actions.rs
// ├── crates/jcode-tui/src/tui/app/remote.rs
// ├── crates/jcode-tui/src/tui/app/remote_followups.rs
// ├── crates/jcode-tui/src/tui/app/retry_policy.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/tests/fallback_resend_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_failover_routes/fallback_offers.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_failover_routes/fallback_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_failover_routes/route_confirmation.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_failover_routes_additional_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_failover_routes_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_02.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── external: std [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/tests/remote_failover_routes.rs
// ├── crates/jcode-tui/src/tui/app/tests/credentials_changed_resend/account_switch_retry.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_04.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/credential_breaker.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/guardrail_reroute.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_failover_routes/fallback_offers.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_failover_routes/fallback_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_failover_routes/route_confirmation.rs
// └── crates/jcode-tui/src/tui/app/tests/remote_failover_routes_additional_tests.rs
fn openai_oauth_route(model: &str) -> crate::provider::ModelRoute {
    crate::provider::ModelRoute {
        catalog_metadata: None,
        model: model.to_string(),
        provider: "OpenAI".to_string(),
        api_method: "openai-oauth".to_string(),
        available: true,
        detail: String::new(),
        usage: None,
        cheapness: None,
    }
}

fn claude_oauth_route(model: &str) -> crate::provider::ModelRoute {
    crate::provider::ModelRoute {
        catalog_metadata: None,
        model: model.to_string(),
        provider: "Anthropic".to_string(),
        api_method: "claude-oauth".to_string(),
        available: true,
        detail: String::new(),
        usage: None,
        cheapness: None,
    }
}

fn remote_exact_failover_fixture() -> (App, crate::tui::backend::RemoteConnection) {
    let mut app = create_test_app();
    app.is_remote = true;
    app.remote_provider_name = Some("Anthropic".into());
    app.remote_provider_model = Some("claude-sonnet-4".into());
    app.session.route_api_method = Some("claude-oauth@claude-1".into());
    app.remote_resolved_credential = Some(jcode_provider_core::ResolvedCredential::Oauth);
    let mut target = openai_oauth_route("gpt-5.4");
    target.api_method = "openai-oauth@openai-fox".into();
    app.remote_model_options = vec![target];
    app.rate_limit_pending_message = Some(PendingRemoteMessage {
        jarvis_voice: false,
        content: "hi".into(),
        images: vec![],
        is_system: false,
        system_reminder: None,
        auto_retry: false,
        retry_attempts: 0,
        retry_at: None,
        overload_attempts: 0,
    });
    app.last_submitted_input = Some("hi".into());
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    let prompt = jcode_provider_core::ProviderFailoverPrompt {
        from_provider: "claude".into(),
        from_label: "Anthropic".into(),
        to_provider: "openai".into(),
        to_label: "OpenAI secondary".into(),
        target_route: Some("openai-oauth@openai-fox:gpt-5.4".into()),
        reason: "OAuth usage exhausted".into(),
        estimated_input_chars: 400,
        estimated_input_tokens: 100,
    };
    app.handle_server_event(
        crate::protocol::ServerEvent::Error {
            id: 21,
            message: prompt.to_error_message(),
            retry_after_secs: None,
            server_resumes: false,
        },
        &mut remote,
    );
    (app, remote)
}

#[test]
fn test_remote_failover_countdown_holds_payload_and_stages_exact_route_after_deadline() {
    with_temp_jcode_home(|| {
        write_test_config(
            "[provider]\ncross_provider_failover = \"countdown\"\nexhausted_usage_immediate_failover = false\n",
        );
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let (mut app, _remote) = remote_exact_failover_fixture();
        assert!(app.pending_provider_failover.is_some());
        assert_eq!(
            app.pending_provider_failover
                .as_ref()
                .unwrap()
                .remote_resend
                .as_ref()
                .unwrap()
                .raw_input
                .as_deref(),
            Some("hi")
        );
        assert!(app.pending_fallback_offer.is_none());
        assert!(app.pending_fallback_resend.is_none());
        assert!(app.pending_route_selection.is_none());
        app.maybe_progress_provider_failover_countdown();
        assert!(app.pending_route_selection.is_none());
        let manual = crate::provider::RouteSelection::from_model_route(&openai_oauth_route(
            "manual-only-model",
        ));
        app.pending_route_selection = Some(manual.clone());
        app.pending_provider_failover.as_mut().unwrap().deadline =
            Instant::now() - Duration::from_secs(1);
        app.maybe_progress_provider_failover_countdown();
        assert!(app.pending_provider_failover.is_none());
        assert_eq!(app.pending_route_selection.as_ref(), Some(&manual));
        assert_eq!(
            app.pending_automatic_failover_route
                .as_ref()
                .unwrap()
                .routed_model_spec(),
            "openai-oauth@openai-fox:gpt-5.4"
        );
        assert_eq!(app.pending_fallback_resend.as_ref().unwrap().content, "hi");
        assert!(!app.pending_turn);
    });
}

#[test]
fn test_remote_definitive_exhaustion_immediately_stages_exact_route_not_resend() {
    with_temp_jcode_home(|| {
        write_test_config("[provider]\ncross_provider_failover = \"countdown\"\n");
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let (app, _remote) = remote_exact_failover_fixture();
        assert!(app.pending_provider_failover.is_none());
        let target = app
            .pending_automatic_failover_route
            .as_ref()
            .expect("immediate route switch");
        assert_eq!(
            target.routed_model_spec(),
            "openai-oauth@openai-fox:gpt-5.4"
        );
        assert!(app.pending_fallback_resend.is_some());
        assert!(app.pending_fallback_offer.is_none());
        assert_eq!(app.remote_provider_name.as_deref(), Some("Anthropic"));
        assert!(!app.pending_turn);
    });
}

#[test]
fn test_remote_failover_first_generic_failure_is_instant_then_countdown_and_bounded() {
    with_temp_jcode_home(|| {
        write_test_config(
            "[provider]\ncross_provider_failover = \"countdown\"\nexhausted_usage_immediate_failover = false\n",
        );
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let (mut app, mut connection) = remote_exact_failover_fixture();
        let pending = app.pending_provider_failover.take().unwrap();
        let mut prompt = pending.prompt;
        let payload = pending.remote_resend;
        app.automatic_failover_targets.clear();
        prompt.reason = "503 temporarily unavailable".into();
        write_test_config("[provider]\ncross_provider_failover = \"countdown\"\n");

        app.handle_provider_failover_prompt_with_payload(prompt.clone(), payload.clone());
        assert!(app.pending_provider_failover.is_none());
        assert!(app.pending_automatic_failover_route.is_some());
        let count = app.display_messages().len();
        app.handle_provider_failover_prompt_with_payload(prompt.clone(), payload.clone());
        assert_eq!(app.display_messages().len(), count);
        assert_eq!(app.automatic_failover_targets.len(), 1);

        // Simulate the acknowledged fallback failing. New targets wait rather
        // than immediately chaining, even if they report definitive exhaustion.
        app.pending_automatic_failover_route = None;
        app.pending_fallback_resend = None;
        prompt.reason = "OAuth usage exhausted".into();
        for index in 2..=3 {
            prompt.target_route = Some(format!("openai-oauth@account-{index}:gpt-5.4"));
            app.handle_provider_failover_prompt_with_payload(prompt.clone(), payload.clone());
            let pending = app
                .pending_provider_failover
                .take()
                .expect("later countdown");
            assert!(pending.deadline > Instant::now() + Duration::from_secs(2));
        }
        prompt.target_route = Some("openai-oauth@account-4:gpt-5.4".into());
        app.handle_provider_failover_prompt_with_payload(prompt.clone(), payload.clone());
        assert!(app.automatic_failover_stopped);
        assert!(app.pending_provider_failover.is_none());
        assert!(app.pending_automatic_failover_route.is_none());
        let count = app.display_messages().len();
        for _ in 0..10 {
            app.handle_server_event(
                crate::protocol::ServerEvent::Error {
                    id: 21,
                    message: prompt.to_error_message(),
                    retry_after_secs: None,
                    server_resumes: false,
                },
                &mut connection,
            );
        }
        assert_eq!(app.display_messages().len(), count);
    });
}

#[test]
fn test_remote_failover_does_not_retry_previously_attempted_target() {
    with_temp_jcode_home(|| {
        write_test_config(
            "[provider]\ncross_provider_failover = \"countdown\"\nexhausted_usage_immediate_failover = false\n",
        );
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let (mut app, _remote) = remote_exact_failover_fixture();
        let pending = app.pending_provider_failover.take().unwrap();
        app.handle_provider_failover_prompt_with_payload(pending.prompt, pending.remote_resend);
        assert!(app.automatic_failover_stopped);
        assert_eq!(app.automatic_failover_targets.len(), 1);
        assert!(app.pending_provider_failover.is_none());
    });
}

#[test]
fn test_new_user_submission_resets_automatic_failover_budget() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut app = create_test_app();
    app.automatic_failover_targets
        .push(AutomaticFailoverAttempt {
            exhausted_account: Some("openai:spent".into()),
            target: "spent-route".into(),
        });
    app.automatic_failover_stopped = true;
    app.input = "a new request".into();
    app.cursor_pos = app.input.len();
    app.submit_input();
    assert!(app.automatic_failover_targets.is_empty());
    assert!(!app.automatic_failover_stopped);
    assert!(app.pending_turn);
}

#[test]
fn test_remote_immediate_failover_dispatches_once_and_suppresses_exhaustion_spam() {
    with_temp_jcode_home(|| {
        write_test_config("[provider]\ncross_provider_failover = \"countdown\"\n");
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let (mut app, mut connection) = remote_exact_failover_fixture();
        let message_count = app.display_messages().len();
        for _ in 0..10 {
            app.handle_server_event(
                crate::protocol::ServerEvent::Error {
                    id: 21,
                    message: "429 usage limit reached; quota exhausted".into(),
                    retry_after_secs: None,
                    server_resumes: false,
                },
                &mut connection,
            );
        }
        assert_eq!(app.display_messages().len(), message_count);
        assert!(app.pending_fallback_offer.is_none());
        assert_eq!(app.pending_fallback_resend.as_ref().unwrap().content, "hi");
        rt.block_on(remote::handle_tick(&mut app, &mut connection));
        let request = app
            .pending_automatic_failover_request_id
            .expect("switch dispatched");
        assert!(app.remote_model_switch_in_flight);
        assert_eq!(
            app.pending_automatic_failover_route
                .as_ref()
                .unwrap()
                .routed_model_spec(),
            "openai-oauth@openai-fox:gpt-5.4"
        );
        rt.block_on(remote::handle_tick(&mut app, &mut connection));
        assert_eq!(app.pending_automatic_failover_request_id, Some(request));
        assert!(app.pending_fallback_resend.is_some());
        assert!(!app.pending_turn);
    });
}

#[test]
fn test_remote_generic_auth_error_arms_countdown_for_exact_pool_route() {
    with_temp_jcode_home(|| {
        write_test_config(
            "[provider]\ncross_provider_failover = \"countdown\"\nexhausted_usage_immediate_failover = false\n",
        );
        seed_failover_openai_accounts();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let (mut app, _remote) = remote_exact_failover_fixture();
        let payload = app.pending_provider_failover.take().unwrap().remote_resend;
        // Discard the fixture's staged switch before testing a fresh error.
        app.automatic_failover_targets.clear();
        assert!(app.offer_fallback_after_error_with_payload("401 invalid API key", payload));
        assert!(app.pending_fallback_offer.is_none());
        let pending = app.pending_provider_failover.as_ref().unwrap();
        assert_eq!(
            pending.prompt.target_route.as_deref(),
            Some("openai-oauth@openai-fox:gpt-5.4")
        );
        assert_eq!(pending.remote_resend.as_ref().unwrap().content, "hi");
    });
}

#[test]
fn test_remote_failover_ignores_confirmation_before_request_is_sent() {
    with_temp_jcode_home(|| {
        write_test_config("[provider]\ncross_provider_failover = \"countdown\"\n");
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let (mut app, mut connection) = remote_exact_failover_fixture();
        app.handle_server_event(
            crate::protocol::ServerEvent::ModelChanged {
                route_selection: None,
                id: 0,
                model: "claude-sonnet-4".into(),
                provider_name: Some("Anthropic".into()),
                error: None,
                provider_oauth_email: None,
                provider_oauth_account_label: Some("claude-1".into()),
                resolved_credential: Some(jcode_provider_core::ResolvedCredential::Oauth),
                reasoning_effort: None,
                context_window: None,
            },
            &mut connection,
        );
        assert!(app.pending_automatic_failover_route.is_some());
        assert!(app.pending_fallback_resend.is_some());
        connection.mark_history_loaded();
        rt.block_on(remote::process_remote_followups(&mut app, &mut connection));
        assert!(!app.is_processing);
        assert!(app.pending_fallback_resend.is_some());
    });
}

#[test]
fn test_remote_failover_stops_when_cross_route_retry_budget_is_spent() {
    with_temp_jcode_home(|| {
        write_test_config("[provider]\ncross_provider_failover = \"countdown\"\n");
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let (mut app, mut connection) = remote_exact_failover_fixture();
        let payload = app.pending_fallback_resend.take().unwrap();
        app.pending_automatic_failover_route = None;
        app.rate_limit_pending_message = Some(PendingRemoteMessage {
            jarvis_voice: false,
            content: payload.content,
            images: payload.images,
            is_system: payload.is_system,
            system_reminder: payload.system_reminder,
            auto_retry: true,
            retry_attempts: App::AUTO_RETRY_MAX_ATTEMPTS,
            overload_attempts: 0,
            retry_at: None,
        });
        let prompt = jcode_provider_core::ProviderFailoverPrompt {
            from_provider: "claude".into(),
            from_label: "Anthropic".into(),
            to_provider: "openai".into(),
            to_label: "OpenAI secondary".into(),
            target_route: Some("openai-oauth@openai-fox:gpt-5.4".into()),
            reason: "OAuth usage exhausted".into(),
            estimated_input_chars: 0,
            estimated_input_tokens: 0,
        };
        app.handle_server_event(
            crate::protocol::ServerEvent::Error {
                id: 23,
                message: prompt.to_error_message(),
                retry_after_secs: None,
                server_resumes: false,
            },
            &mut connection,
        );
        assert!(app.pending_provider_failover.is_none());
        assert!(app.pending_automatic_failover_route.is_none());
        assert!(app.pending_automatic_failover_request_id.is_none());
        assert!(app.rate_limit_pending_message.is_none());
        assert_eq!(app.input, "hi");
        assert!(
            app.display_messages()
                .iter()
                .any(|m| m.content.contains("Stopped automatic failover"))
        );
    });
}

#[path = "remote_failover_routes/route_confirmation.rs"]
mod route_confirmation;

#[path = "remote_failover_routes/fallback_selection.rs"]
mod fallback_selection;

#[path = "remote_failover_routes/fallback_offers.rs"]
mod fallback_offers;

/// Serverless quota failover: automatic resend, login rotation and no-replay cases.
#[path = "fallback_resend_tests.rs"]
mod fallback_resend_tests;

#[path = "remote_failover_routes_additional_tests.rs"]
mod additional_test_remote_background_shortcut_during_connection_phase;

include!("remote_failover_routes_helpers_01.rs");

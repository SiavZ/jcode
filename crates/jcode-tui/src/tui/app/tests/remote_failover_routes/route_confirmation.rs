// Purpose: Exercise manual and automatic switches, confirmation loss and rejection.
// Invariants: Wait for exact confirmation before resending and release or restore pending work on failure.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/remote_failover_routes/route_confirmation.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-provider-core/src/credentials.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/preview.rs
// ├── crates/jcode-tui/src/tui/app/model_context_countdown.rs
// ├── crates/jcode-tui/src/tui/app/model_context_offers.rs
// ├── crates/jcode-tui/src/tui/app/remote.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_event_handlers.rs
// ├── crates/jcode-tui/src/tui/app/remote_followups.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_failover_routes.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_02.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

#[test]
fn test_remote_manual_fallback_waits_for_request_dispatch() {
    with_temp_jcode_home(|| {
        write_test_config("[provider]\ncross_provider_failover = \"manual\"\n");
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let (mut app, mut connection) = remote_exact_failover_fixture();
        connection.mark_history_loaded();
        assert!(app.apply_pending_fallback_offer());
        assert!(app.pending_route_selection.is_some());
        assert_eq!(
            app.session.route_api_method.as_deref(),
            Some("claude-oauth@claude-1")
        );
        rt.block_on(remote::process_remote_followups(&mut app, &mut connection));
        assert!(!app.is_processing);
        assert!(app.pending_fallback_resend.is_some());
    });
}

#[test]
fn test_remote_failover_resends_only_after_exact_confirmation() {
    with_temp_jcode_home(|| {
        write_test_config("[provider]\ncross_provider_failover = \"countdown\"\n");
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        for mismatch in ["none", "model", "account", "credential", "provider"] {
            let (mut app, mut connection) = remote_exact_failover_fixture();
            connection.mark_history_loaded();
            app.pending_automatic_failover_request_id = Some(22);
            app.remote_model_switch_in_flight = true;
            app.handle_server_event(
                crate::protocol::ServerEvent::ModelChanged {
                    route_selection: None,
                    id: 22,
                    model: if mismatch == "model" {
                        "wrong-model"
                    } else {
                        "gpt-5.4"
                    }
                    .into(),
                    provider_name: Some(
                        if mismatch == "provider" {
                            "Anthropic"
                        } else {
                            "OpenAI"
                        }
                        .into(),
                    ),
                    error: None,
                    provider_oauth_email: None,
                    provider_oauth_account_label: Some(
                        if mismatch == "account" {
                            "wrong-account"
                        } else {
                            "openai-fox"
                        }
                        .into(),
                    ),
                    resolved_credential: Some(if mismatch == "credential" {
                        jcode_provider_core::ResolvedCredential::ApiKey
                    } else {
                        jcode_provider_core::ResolvedCredential::Oauth
                    }),
                    reasoning_effort: None,
                    context_window: None,
                },
                &mut connection,
            );
            rt.block_on(remote::process_remote_followups(&mut app, &mut connection));
            assert!(app.pending_automatic_failover_request_id.is_none());
            assert!(app.pending_automatic_failover_route.is_none());
            assert!(app.pending_fallback_resend.is_none());
            assert!(!app.remote_model_switch_in_flight);
            if mismatch == "none" {
                assert!(app.is_processing);
                assert_eq!(
                    app.rate_limit_pending_message
                        .as_ref()
                        .unwrap()
                        .retry_attempts,
                    1
                );
                assert_eq!(
                    app.rate_limit_pending_message.as_ref().unwrap().content,
                    "hi"
                );
                assert_eq!(
                    app.remote_provider_oauth_account_label.as_deref(),
                    Some("openai-fox")
                );
            } else {
                assert!(!app.is_processing, "{mismatch}");
                assert_eq!(app.input, "hi");
                assert!(
                    app.display_messages()
                        .iter()
                        .any(|m| m.content.contains("did not confirm"))
                );
            }
        }
    });
}

#[test]
fn test_remote_failover_control_error_releases_switch_without_retry() {
    with_temp_jcode_home(|| {
        write_test_config("[provider]\ncross_provider_failover = \"countdown\"\n");
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let (mut app, mut connection) = remote_exact_failover_fixture();
        app.pending_automatic_failover_request_id = Some(22);
        app.remote_model_switch_in_flight = true;
        app.handle_server_event(
            crate::protocol::ServerEvent::Error {
                id: 22,
                message: "Target is no longer available".into(),
                retry_after_secs: Some(60),
                server_resumes: false,
            },
            &mut connection,
        );
        assert!(app.pending_automatic_failover_request_id.is_none());
        assert!(app.pending_automatic_failover_route.is_none());
        assert!(app.pending_fallback_resend.is_none());
        assert!(!app.remote_model_switch_in_flight);
        assert!(app.rate_limit_reset.is_none());
        assert!(app.rate_limit_pending_message.is_none());
        assert_eq!(app.input, "hi");
    });
}

#[test]
fn test_remote_failover_disconnect_does_not_wait_for_lost_confirmation() {
    with_temp_jcode_home(|| {
        write_test_config("[provider]\ncross_provider_failover = \"countdown\"\n");
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let (mut app, _connection) = remote_exact_failover_fixture();
        app.pending_automatic_failover_request_id = Some(22);
        app.remote_model_switch_in_flight = true;
        let mut state = remote::RemoteRunState::default();
        remote::handle_disconnect(&mut app, &mut state, None);
        assert!(app.pending_automatic_failover_request_id.is_none());
        assert!(app.pending_automatic_failover_route.is_none());
        assert!(app.pending_fallback_resend.is_none());
        assert!(!app.remote_model_switch_in_flight);
        assert_eq!(app.input, "hi");
    });
}

#[test]
fn test_remote_failover_confirmation_timeout_restores_prompt_once() {
    with_temp_jcode_home(|| {
        write_test_config("[provider]\ncross_provider_failover = \"countdown\"\n");
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let (mut app, mut connection) = remote_exact_failover_fixture();
        app.pending_automatic_failover_request_id = Some(22);
        app.pending_automatic_failover_started = Some(Instant::now() - Duration::from_secs(31));
        app.remote_model_switch_in_flight = true;
        rt.block_on(remote::handle_tick(&mut app, &mut connection));
        assert!(app.pending_automatic_failover_request_id.is_none());
        assert!(app.pending_automatic_failover_started.is_none());
        assert!(app.pending_automatic_failover_route.is_none());
        assert!(app.pending_fallback_resend.is_none());
        assert!(!app.remote_model_switch_in_flight);
        assert_eq!(app.input, "hi");
        let messages = app.display_messages().len();
        rt.block_on(remote::handle_tick(&mut app, &mut connection));
        assert_eq!(app.display_messages().len(), messages);
    });
}

#[test]
fn test_rejected_remote_automatic_route_retains_old_identity_and_drops_payload() {
    with_temp_jcode_home(|| {
        write_test_config(
            "[provider]\ncross_provider_failover = \"countdown\"\nexhausted_usage_immediate_failover = false\n",
        );
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let (mut app, mut remote) = remote_exact_failover_fixture();
        app.session.route_api_method = Some("claude-oauth@claude-1".into());
        app.pending_provider_failover.as_mut().unwrap().deadline =
            Instant::now() - Duration::from_secs(1);
        app.maybe_progress_provider_failover_countdown();
        assert_eq!(
            app.session.route_api_method.as_deref(),
            Some("claude-oauth@claude-1")
        );
        app.remote_model_switch_in_flight = true;
        app.pending_automatic_failover_request_id = Some(22);
        app.pending_fallback_resend
            .as_mut()
            .unwrap()
            .images
            .push(("image/png".into(), "image-data".into()));
        app.handle_server_event(
            crate::protocol::ServerEvent::ModelChanged {
                route_selection: None,
                id: 0,
                model: "unrelated-model".into(),
                provider_name: Some("Other".into()),
                error: None,
                provider_oauth_email: None,
                provider_oauth_account_label: None,
                resolved_credential: None,
                reasoning_effort: None,
                context_window: None,
            },
            &mut remote,
        );
        assert!(app.remote_model_switch_in_flight);
        assert!(app.pending_automatic_failover_route.is_some());
        assert!(app.pending_fallback_resend.is_some());
        assert_eq!(app.pending_automatic_failover_request_id, Some(22));
        app.handle_server_event(
            crate::protocol::ServerEvent::ModelChanged {
                route_selection: None,
                id: 22,
                model: "claude-sonnet-4".into(),
                provider_name: None,
                error: Some("Target is no longer in the auto-switch pool".into()),
                provider_oauth_email: None,
                provider_oauth_account_label: None,
                resolved_credential: None,
                reasoning_effort: None,
                context_window: None,
            },
            &mut remote,
        );
        assert_eq!(
            app.session.route_api_method.as_deref(),
            Some("claude-oauth@claude-1")
        );
        assert_eq!(
            app.remote_provider_model.as_deref(),
            Some("claude-sonnet-4")
        );
        assert!(app.pending_automatic_failover_route.is_none());
        assert!(app.pending_fallback_resend.is_none());
        assert!(!app.remote_model_switch_in_flight);
        assert_eq!(app.input, "hi [image 1]");
        app.sync_model_picker_preview_from_input();
        assert_eq!(
            app.pending_images,
            vec![("image/png".into(), "image-data".into())]
        );
        assert!(app.pending_automatic_failover_request_id.is_none());
    });
}

// Purpose: Check account ordering, exclusions, user cancellation and updated fallback preferences.
// Invariants: Skip exhausted accounts and restore attachments on cancellation while allowing typed follow-ups to queue.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/remote_failover_routes/fallback_selection.rs
// ├── crates/jcode-base/src/auth/account_pool.rs
// ├── crates/jcode-provider-core/src/credentials.rs
// ├── crates/jcode-tui/src/tui/app/input/editing.rs
// ├── crates/jcode-tui/src/tui/app/model_context_countdown.rs
// ├── crates/jcode-tui/src/tui/app/model_context_fallback_recovery.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_failover_routes.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_02.rs
// ├── external: crossterm [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

#[test]
fn serverless_quota_excludes_the_current_login_even_if_it_ranks_first() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    for (enabled, excluded, expect_switch) in [
        (true, None, true),
        (false, None, false),
        (true, Some("openai:openai-otter"), false),
        (true, Some("openai:openai-fox"), false),
    ] {
        with_temp_jcode_home(|| {
            write_test_config(&format!(
                "[provider]\ncross_provider_failover = \"countdown\"\nsame_provider_account_failover = {enabled}\n"
            ));
            seed_failover_openai_accounts();
            let model = "gpt-6.3-astra";
            let mut app = create_test_app();
            app.is_remote = true;
            app.remote_provider_name = Some("serverless".into());
            app.remote_provider_model = Some(model.into());
            app.remote_resolved_credential = Some(jcode_provider_core::ResolvedCredential::Oauth);
            app.remote_provider_oauth_account_label = Some("openai-otter".into());
            app.session.route_api_method = None;
            app.remote_model_options = ["openai-otter", "openai-fox"]
                .into_iter()
                .map(|label| {
                    crate::provider::populate_account_models_for_scope(label, vec![model.into()]);
                    let mut route = openai_oauth_route(model);
                    route.api_method = format!("openai-oauth@{label}");
                    route.provider = format!("OpenAI ({label})");
                    route
                })
                .collect();
            crate::auth::account_pool::AccountPool {
                excluded: excluded.into_iter().map(str::to_owned).collect(),
                ..Default::default()
            }
            .save()
            .unwrap();
            assert!(app.offer_fallback_after_error_with_payload(
                "selected serverless account has exhausted its usage quota",
                Some(super::failover_recovery::failover_test_payload(Some("question"))),
            ));
            assert_eq!(
                app.pending_automatic_failover_route.is_some(),
                expect_switch
            );
            let selection = app
                .pending_automatic_failover_route
                .as_ref()
                .or_else(|| {
                    app.pending_fallback_offer
                        .as_ref()
                        .map(|offer| &offer.selection)
                })
                .expect("manual alternative when automatic switching is disabled");
            assert_eq!(selection.api_method, "openai-oauth@openai-fox");
        });
    }
}

#[test]
fn test_generic_auto_fallback_skips_excluded_target_and_can_leave_broken_source() {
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
        app.session.route_api_method = Some("claude-api".into());
        app.remote_resolved_credential = Some(jcode_provider_core::ResolvedCredential::ApiKey);
        let mut preferred = claude_oauth_route("claude-sonnet-4");
        preferred.api_method = "claude-oauth@claude-1".into();
        app.remote_model_options.insert(0, preferred);
        let mut pool = crate::auth::account_pool::AccountPool {
            members: vec!["anthropic-api".into(), "openai:openai-fox".into()],
            excluded: vec!["claude:claude-1".into()],
            ..Default::default()
        };
        pool.save().unwrap();
        assert!(
            app.offer_fallback_after_error_with_payload("401 invalid API key", payload.clone())
        );
        assert_eq!(
            app.pending_provider_failover
                .as_ref()
                .unwrap()
                .prompt
                .target_route
                .as_deref(),
            Some("openai-oauth@openai-fox:gpt-5.4")
        );
        app.pending_provider_failover = None;
        // Start an independent recovery scenario, not a retry of the target
        // already proposed above (which the bounded-loop guard must reject).
        app.automatic_failover_targets.clear();
        pool.members.retain(|key| key != "anthropic-api");
        pool.excluded.push("anthropic-api".into());
        pool.save().unwrap();
        assert!(app.offer_fallback_after_error_with_payload("401 invalid API key", payload));
        // A broken source credential cannot serve the turn. Leaving it does
        // not require pool membership, but the target must still be approved.
        // Excluding the source must not stall an otherwise consented switch.
        assert!(app.pending_fallback_offer.is_none());
        assert_eq!(
            app.pending_provider_failover
                .as_ref()
                .unwrap()
                .prompt
                .target_route
                .as_deref(),
            Some("openai-oauth@openai-fox:gpt-5.4")
        );
    });
}

#[test]
fn test_generic_auto_fallback_respects_explicit_pool_account_order() {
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
        let mut earlier_catalog_route = openai_oauth_route("gpt-5.4");
        earlier_catalog_route.api_method = "openai-oauth@openai-otter".into();
        app.remote_model_options.insert(0, earlier_catalog_route);
        crate::auth::account_pool::AccountPool {
            members: vec!["openai:openai-fox".into(), "openai:openai-otter".into()],
            excluded: vec![],
            ..Default::default()
        }
        .save()
        .unwrap();
        assert!(app.offer_fallback_after_error_with_payload("401 invalid API key", payload));
        assert_eq!(
            app.pending_provider_failover
                .as_ref()
                .unwrap()
                .prompt
                .target_route
                .as_deref(),
            Some("openai-oauth@openai-fox:gpt-5.4")
        );
    });
}

#[test]
fn test_generic_quota_fallback_skips_exhausted_account_sibling_model() {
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
        app.remote_provider_name = Some("OpenAI".into());
        app.remote_provider_model = Some("gpt-5.4".into());
        app.session.route_api_method = Some("openai-oauth@openai-otter".into());
        let mut exhausted_sibling = openai_oauth_route("gpt-5.2");
        exhausted_sibling.api_method = "openai-oauth@openai-otter".into();
        app.remote_model_options.insert(0, exhausted_sibling);
        crate::auth::account_pool::AccountPool {
            members: vec!["openai:openai-otter".into(), "openai:openai-fox".into()],
            excluded: vec![],
            ..Default::default()
        }
        .save()
        .unwrap();
        assert!(app.offer_fallback_after_error_with_payload(
            "429 usage limit reached; quota exhausted",
            payload
        ));
        let target = app
            .pending_provider_failover
            .as_ref()
            .unwrap()
            .prompt
            .target_route
            .as_deref();
        assert_eq!(target, Some("openai-oauth@openai-fox:gpt-5.4"));
        assert!(app.pending_fallback_offer.is_none());
    });
}

#[test]
fn test_remote_failover_esc_cancels_without_route_request_or_resend() {
    with_temp_jcode_home(|| {
        write_test_config(
            "[provider]\ncross_provider_failover = \"countdown\"\nexhausted_usage_immediate_failover = false\n",
        );
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let (mut app, mut remote) = remote_exact_failover_fixture();
        rt.block_on(remote::handle_remote_key_event(
            &mut app,
            crossterm::event::KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            &mut remote,
        ))
        .unwrap();
        assert!(app.pending_provider_failover.is_none());
        assert!(app.pending_fallback_resend.is_none());
        assert!(app.pending_route_selection.is_none());
        assert_eq!(app.input, "hi");
    });
}

#[test]
fn test_remote_failover_typing_and_enter_queue_instead_of_canceling() {
    with_temp_jcode_home(|| {
        write_test_config(
            "[provider]\ncross_provider_failover = \"countdown\"\nexhausted_usage_immediate_failover = false\n",
        );
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let (mut app, mut remote) = remote_exact_failover_fixture();
        app.input.clear();
        app.cursor_pos = 0;
        for key in [KeyCode::Char('n'), KeyCode::Char('x'), KeyCode::Enter] {
            rt.block_on(remote::handle_remote_key_event(
                &mut app,
                crossterm::event::KeyEvent::new(key, KeyModifiers::NONE),
                &mut remote,
            ))
            .unwrap();
            assert!(
                app.pending_provider_failover.is_some(),
                "{key:?} must not cancel the account switch"
            );
        }
        assert!(app.input.is_empty());
        assert_eq!(app.queued_messages, vec!["nx".to_string()]);
        assert!(
            !app.display_messages
                .iter()
                .any(|message| message.content.contains("Auto-switch canceled"))
        );
    });
}

#[test]
fn test_cancel_image_only_failover_restores_attachments() {
    with_temp_jcode_home(|| {
        write_test_config(
            "[provider]\ncross_provider_failover = \"countdown\"\nexhausted_usage_immediate_failover = false\n",
        );
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let (mut app, _remote) = remote_exact_failover_fixture();
        app.input.clear();
        let payload = app
            .pending_provider_failover
            .as_mut()
            .unwrap()
            .remote_resend
            .as_mut()
            .unwrap();
        payload.content.clear();
        payload.raw_input = Some(String::new());
        payload.images = vec![("image/png".into(), "image-data".into())];
        app.cancel_pending_provider_failover("Canceled");
        assert_eq!(app.input, "[image 1]");
        input::insert_input_text(&mut app, "restored ");
        assert!(app.input.contains("[image 1]"));
        assert_eq!(
            app.pending_images,
            vec![("image/png".into(), "image-data".into())]
        );
        assert!(app.pending_provider_failover.is_none());
    });
}

#[test]
fn test_pending_failover_honors_changed_manual_configuration() {
    with_temp_jcode_home(|| {
        write_test_config(
            "[provider]\ncross_provider_failover = \"countdown\"\nexhausted_usage_immediate_failover = false\n",
        );
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let (mut app, _remote) = remote_exact_failover_fixture();
        write_test_config("[provider]\ncross_provider_failover = \"manual\"\n");
        app.pending_provider_failover.as_mut().unwrap().deadline =
            Instant::now() - Duration::from_secs(1);
        app.maybe_progress_provider_failover_countdown();
        assert!(app.pending_provider_failover.is_none());
        assert!(app.pending_route_selection.is_none());
        assert!(app.pending_fallback_resend.is_none());
    });
}

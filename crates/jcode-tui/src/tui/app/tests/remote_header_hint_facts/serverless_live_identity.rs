// Purpose: Check that a hosted response updates the shown account, router and usage.
// Invariants: Show the account that answered, not the pinned model or the login hint.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/remote_header_hint_facts/serverless_live_identity.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/remote_account_switch_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_header_hint_facts.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// └── external: tokio [test]
#[test]
fn serverless_live_identity_repaints_router_and_usage() {
    use crate::protocol::{ServerEvent, TurnIdentity};
    use crate::tui::info_widget::{AuthMethod, UsageProvider};
    use crate::tui::ui::{header, prepare};
    with_temp_jcode_home(|| {
        let _render = scroll_render_test_lock();
        let _env = EnvRestoreGuard::capture(["JCODE_SSH_REMOTE"]);
        crate::env::remove_var("JCODE_SSH_REMOTE");
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) {
                prepare::set_prep_cache_enabled_for_tests(false);
                prepare::invalidate_header_prep_cache();
                header::set_test_logins(&[]);
                crate::usage::clear_remote_account_usage();
            }
        }
        let _reset = Reset;
        let mut app = provisional_facts_app(HOSTED_IDENTITY_MODEL);
        app.remote_provider_name = Some("serverless".into());
        app.remote_session_facts_provisional = false;
        app.remote_provider_oauth_account_label = Some("personal".into());
        app.session.route_api_method = Some("openai-oauth@personal".into());
        app.clear_remote_startup_phase();
        app.token_accounting.total_input_tokens = 42;
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(180, 40)).unwrap();
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let _guard = rt.enter();
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        prepare::set_prep_cache_enabled_for_tests(true);
        header::set_test_logins(&[
            ("openai", "personal", "alice@example.test"),
            ("openai", "work", "bob@example.test"),
        ]);
        let usage = |label, ratio| {
            let mut row = remote_account_fixture(label);
            row.five_hour_ratio = Some(ratio);
            row.primary_label = Some("5-hour".into());
            row
        };
        crate::usage::set_remote_account_usage(
            vec![],
            vec![usage("personal", 1.0), usage("work", 1.0)],
        );
        let identity = |turn_id| TurnIdentity {
            runtime_generation: "runtime".into(),
            turn_id,
        };
        let update = |turn_id, label| ServerEvent::TurnEvent {
            identity: identity(turn_id),
            event: Box::new(serverless_identity_event(0, label)),
            usage_recovery: None,
        };
        app.handle_server_event(
            ServerEvent::TurnStarted {
                identity: identity(2),
            },
            &mut remote,
        );
        let overview = |app: &App| {
            let mut data = app.info_widget_data();
            data.usage_display_used = false;
            crate::tui::info_widget_overview::render_overview_usage(&data, 40)
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("\n")
        };
        let check_frame = |frame: &str, tag: &str, active: &str, auth: &str| {
            assert!(frame.contains(tag), "{frame}");
            let selected: Vec<_> = frame
                .lines()
                .filter(|line| line.trim_start().starts_with("> ") && line.contains("openai"))
                .collect();
            assert!(
                selected.last().is_some_and(|row| row.contains(active)),
                "{frame}"
            );
            assert!(frame.lines().last().unwrap().contains(auth), "{frame}");
        };
        // Exhaustion alone cannot establish service or switch to an API key.
        let prior = render_and_snap(&app, &mut terminal);
        assert!(!prior.contains("still serving via OAuth"));
        assert!(!app.handle_server_event(update(1, None), &mut remote));
        assert!(app.handle_server_event(update(2, Some("personal")), &mut remote));
        let first = render_and_snap(&app, &mut terminal);
        check_frame(&first, "oauth:openai", "a***e@example.test", "OAuth");
        assert!(first.contains("still serving via OAuth"), "{first}");
        assert!(overview(&app).contains("0% left"));

        app.usage_reset.openai_quota_rejected = true;
        let before = app.display_messages.len();
        assert!(app.handle_server_event(update(2, None), &mut remote));
        let api = render_and_snap(&app, &mut terminal);
        check_frame(&api, "api-key:openai", "API key", "API key");
        assert!(!api.contains("still serving via OAuth"));
        assert!(
            !api.contains("Serverless →") && !api.contains("metered API key"),
            "{api}"
        );
        assert_eq!(
            api.matches("Account router").count(),
            first.matches("Account router").count() + 1,
            "{api}"
        );
        // The access method must survive compaction on a normal split terminal.
        let mut split = ratatui::Terminal::new(ratatui::backend::TestBackend::new(60, 32)).unwrap();
        let compact = render_and_snap(&app, &mut split);
        let footer = compact.lines().last().unwrap();
        assert!(
            footer.contains("API key OpenAI GPT-6.3 Astra") && !footer.contains("OAuth"),
            "{compact}"
        );
        assert_eq!(app.startup_oauth_account_label(), None);
        assert_eq!(app.kv_cache_account(), None);
        let data = app.info_widget_data();
        assert_eq!(data.auth_method, AuthMethod::OpenAIApiKey);
        assert_eq!(data.usage_info.unwrap().provider, UsageProvider::CostBased);
        assert!(overview(&app).contains("API key · 42 in + 0 out"));
        app.status_notice = None;
        assert!(!app.handle_server_event(update(2, None), &mut remote));
        assert!(app.status_notice.is_none());
        assert_eq!(app.display_messages.len(), before + 1);

        crate::usage::set_remote_account_usage(
            vec![],
            vec![usage("personal", 1.0), usage("work", 0.25)],
        );
        assert!(app.handle_server_event(update(2, Some("work")), &mut remote));
        let recovered = render_and_snap(&app, &mut terminal);
        check_frame(&recovered, "oauth:openai", "b***b@example.test", "OAuth");
        assert_eq!(app.info_widget_data().auth_method, AuthMethod::OpenAIOAuth);
        assert!(overview(&app).contains("75% left"));
        assert_eq!(
            app.session.route_api_method.as_deref(),
            Some("openai-oauth@personal")
        );
        assert_eq!(app.display_messages.len(), before + 2);
        assert!(app.handle_server_event(update(2, Some("personal")), &mut remote));
        assert!(!app.handle_server_event(update(2, Some("personal")), &mut remote));
        assert!(app.status_notice.is_none());
        let routes = &app.display_messages[before..];
        assert_eq!(routes.len(), 3);
        for (notice, key) in routes
            .iter()
            .zip(["openai-api", "openai:work", "openai:personal"])
        {
            assert_eq!(notice.title.as_deref(), Some("Account router"));
            assert_eq!(notice.content, key);
        }
        // Exercise a fresh body layout, not just the original cached rows.
        let mut resized =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(130, 52)).unwrap();
        let history = render_and_snap(&app, &mut resized);
        let markers: Vec<_> = history
            .lines()
            .filter(|row| row.trim_start().starts_with("> ") && row.contains("openai"))
            .collect();
        assert!(markers.len() >= 3, "{history}");
        for (row, expected) in
            markers
                .iter()
                .rev()
                .zip(["a***e@example.test", "b***b@example.test", "API key"])
        {
            assert!(row.contains(expected), "{history}");
        }
        assert!(
            !history.contains("Serverless →") && !history.contains("alice@example.test"),
            "{history}"
        );
    });
}

#[test]
fn serverless_live_identity_displays_the_response_not_the_model_pin() {
    use crate::protocol::{ServerEvent, TurnIdentity};
    with_temp_jcode_home(|| {
        let _render = scroll_render_test_lock();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let mut app = provisional_facts_app("unclassified-alias");
        app.remote_provider_name = Some("serverless".into());
        app.remote_session_facts_provisional = false;
        app.remote_provider_oauth_account_label = Some("personal".into());
        app.session.route_api_method = Some("openai-oauth@personal".into());
        app.clear_remote_startup_phase();
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        let turn = |turn_id| TurnIdentity {
            runtime_generation: "live".into(),
            turn_id,
        };
        let observe = |id, model: &str| ServerEvent::TurnEvent {
            identity: turn(id),
            event: Box::new(ServerEvent::UpstreamProvider {
                provider: "openai".into(),
                model: Some(model.into()),
                auth_method: Some(jcode_provider_core::ServingAuth::Oauth),
            }),
            usage_recovery: None,
        };
        app.handle_server_event(ServerEvent::TurnStarted { identity: turn(3) }, &mut remote);
        assert!(app.handle_server_event(observe(3, "gpt-6.3-astra"), &mut remote));
        assert!(!app.handle_server_event(observe(2, "gpt-stale"), &mut remote));
        assert!(!app.handle_server_event(observe(3, "invalid\nmodel"), &mut remote));
        assert!(!app.handle_server_event(observe(3, "gpt-6.3-astra"), &mut remote));
        assert_eq!(app.remote_provider_name.as_deref(), Some("serverless"));
        assert_eq!(
            app.remote_provider_model.as_deref(),
            Some("unclassified-alias")
        );
        assert_eq!(
            app.session.route_api_method.as_deref(),
            Some("openai-oauth@personal")
        );
        assert!(app.display_messages.is_empty());
        for width in [32, 40, 60, 120] {
            let mut terminal =
                ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, 32)).unwrap();
            let frame = render_and_snap(&app, &mut terminal);
            let footer = frame.lines().last().unwrap();
            assert!(
                footer.contains("OAuth OpenAI GPT-6.3 Astra"),
                "{width}: {frame}"
            );
        }
        assert!(app.handle_server_event(serverless_identity_event(75, None), &mut remote));
        assert!(app.serving_route().is_none());
    });
}

#[test]
fn serverless_worker_overscroll_uses_the_transport_not_model_family_or_login_hint() {
    use crate::protocol::{ServerEvent, TurnIdentity};
    use jcode_provider_core::ServingAuth;
    with_temp_jcode_home(|| {
        let _render = scroll_render_test_lock();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let mut app = provisional_facts_app("gpt-6.3-astra");
        app.remote_provider_name = Some("serverless".into());
        app.remote_session_facts_provisional = false;
        app.remote_resolved_credential = None;
        app.clear_remote_startup_phase();
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        let identity = TurnIdentity {
            runtime_generation: "worker".into(),
            turn_id: 1,
        };
        app.handle_server_event(
            ServerEvent::TurnStarted {
                identity: identity.clone(),
            },
            &mut remote,
        );
        let report = |provider: &str, model: Option<&str>, auth_method| ServerEvent::TurnEvent {
            identity: identity.clone(),
            event: Box::new(ServerEvent::UpstreamProvider {
                provider: provider.into(),
                model: model.map(str::to_string),
                auth_method,
            }),
            usage_recovery: None,
        };
        for (provider, method, expected) in [
            ("gemini", ServingAuth::ApiKey, "API key Gemini"),
            ("gemini", ServingAuth::Oauth, "OAuth Gemini"),
            ("Local", ServingAuth::NoAuth, "No auth Local"),
            (
                "openrouter",
                ServingAuth::ApiKey,
                "API key OpenRouter/Compute",
            ),
        ] {
            assert!(app.handle_server_event(
                report(provider, Some("gpt-7.1-echo"), Some(method)),
                &mut remote
            ));
            if provider == "openrouter" {
                assert!(app.handle_server_event(report("Compute", None, None), &mut remote));
            }
            let mut terminal =
                ratatui::Terminal::new(ratatui::backend::TestBackend::new(60, 32)).unwrap();
            let frame = render_and_snap(&app, &mut terminal);
            let footer = frame.lines().last().unwrap();
            assert!(
                footer.contains(&format!("{expected} GPT-7.1 Echo")),
                "{footer}"
            );
            assert_eq!(app.remote_resolved_credential, None);
            assert_eq!(app.remote_provider_model.as_deref(), Some("gpt-6.3-astra"));
            assert_eq!(app.confirmed_serverless_account_key(), None);
            assert!(app.display_messages.is_empty());
        }
    });
}

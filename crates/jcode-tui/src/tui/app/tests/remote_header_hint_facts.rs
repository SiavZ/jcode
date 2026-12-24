// Purpose: Check first-frame session facts, hosted startup limits and the first model confirmation.
// Invariants: Initial confirmation stays quiet, and only a later model change is announced.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/remote_header_hint_facts.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/model_context.rs
// ├── crates/jcode-tui/src/tui/app/remote_header_hint.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/remote_account_switch_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_header_hint_facts/account_acknowledgements.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_header_hint_facts/serverless_identity_lifecycle.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_header_hint_facts/serverless_live_identity.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/info_widget.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── external: serde_json [test]
// └── external: tokio [test]
// First-frame session facts seeded from the last launch (`remote_header_hint`).

#[test]
fn serverless_startup_limits_render_until_the_first_live_report() {
    use crate::tui::{info_widget_overview::render_overview_usage, ui::header};
    with_temp_jcode_home(|| {
        let _render = crate::tui::ui::render_state_test_lock();
        let _env = EnvRestoreGuard::capture(["JCODE_SSH_REMOTE", "JCODE_SOCKET"]);
        crate::env::remove_var("JCODE_SSH_REMOTE");
        crate::env::remove_var("JCODE_SOCKET");
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) {
                header::set_test_logins(&[]);
                crate::usage::clear_remote_account_usage();
            }
        }
        let _reset = Reset;
        let mut app = provisional_facts_app("gpt-6.1-sol");
        app.remote_provider_name = Some("OpenAI".into());
        app.remote_provider_oauth_account_label = Some("work".into());
        app.remote_session_facts_provisional = false;
        app.clear_remote_startup_phase();
        let report = |ratio| {
            let mut row = remote_account_fixture("work");
            row.email = Some("alice@example.test".into());
            row.primary_label = Some("5-hour".into());
            row.five_hour_ratio = Some(ratio);
            row
        };
        let weekly_report = |ratio, days, hours| {
            let reset = chrono::Utc::now()
                + chrono::TimeDelta::days(days)
                + chrono::TimeDelta::hours(hours)
                + chrono::TimeDelta::minutes(30);
            let mut row = report(ratio);
            row.secondary_label = Some("7-day".into());
            row.seven_day_ratio = Some(1.0);
            row.seven_day_resets_at = Some(reset.to_rfc3339());
            row
        };
        let receive = |app: &mut App, openai| {
            // Dropping the runtime also joins the background cache writer.
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            let _guard = runtime.enter();
            let event = crate::protocol::ServerEvent::AccountUsage {
                id: 1,
                anthropic: vec![],
                openai,
                cli_accounts: vec![],
                recoveries: vec![],
            };
            assert!(
                app.handle_server_event(event, &mut crate::tui::backend::RemoteConnection::dummy())
            );
        };
        let overview = |app: &App| {
            let mut data = app.info_widget_data();
            data.usage_display_used = false;
            render_overview_usage(&data, 32)
                .into_iter()
                .map(|line| line.to_string())
                .collect::<Vec<_>>()
                .join("\n")
        };
        let header = |app: &App| {
            let (main, extra) = header::build_header_sections(app, 100);
            main.iter()
                .chain(&extra)
                .map(|line| line.to_string())
                .collect::<Vec<_>>()
                .join("\n")
        };
        let launch = || {
            crate::usage::clear_remote_account_usage();
            header::set_test_logins(&[("openai", "work", "alice@example.test")]);
        };
        launch();
        assert!(overview(&app).contains("Loading…"));
        assert!(header(&app).contains("limits pending"));
        receive(&mut app, vec![weekly_report(0.25, 2, 14)]);

        crate::server::set_socket_path("/unrelated/custom.sock");
        launch();
        assert!(overview(&app).contains("Loading…"));
        assert!(header(&app).contains("limits pending"));

        // A fresh serverless daemon has a new socket and no daemon mirror.
        crate::server::set_socket_path(&format!(
            "/tmp/jcode-serverless-{}.sock",
            std::process::id()
        ));
        app.remote_provider_name = Some("serverless".into());
        launch();
        let pending = header(&app);
        assert!(
            pending.contains("75% left") && pending.contains("cached"),
            "{pending}"
        );
        assert!(pending.contains("0% left · resets in 2d 14h"), "{pending}");
        assert!(!pending.contains("limits pending"));
        let sidebar = overview(&app);
        assert!(
            sidebar.contains("75% left") && sidebar.contains("cached"),
            "{sidebar}"
        );
        assert!(!crate::usage::remote_account_usage_received());
        assert!(crate::usage::remote_account_list().is_none());
        app.remote_provider_oauth_account_label = Some("other".into());
        assert!(overview(&app).contains("Loading…"));
        app.remote_provider_oauth_account_label = Some("work".into());
        app.remote_provider_oauth_email = Some(crate::protocol::ProviderOAuthEmail::new(
            "mismatch@example.test",
        ));
        assert!(overview(&app).contains("Loading…"));
        app.remote_provider_oauth_email = None;
        app.usage_reset.openai_quota_rejected = true;
        assert!(overview(&app).contains("Usage limit reached"));
        app.usage_reset.openai_quota_rejected = false;

        receive(&mut app, vec![weekly_report(0.6, 4, 9)]);
        let live_header = header(&app);
        assert!(
            live_header.contains("0% left · resets in 4d 9h"),
            "{live_header}"
        );
        assert!(!live_header.contains("2d 14h"), "{live_header}");
        for text in [live_header, overview(&app)] {
            assert!(text.contains("40% left"), "{text}");
            assert!(
                !text.contains("cached") && !text.contains("75% left"),
                "{text}"
            );
        }
        let mut error = report(0.6);
        error.five_hour_ratio = None;
        error.error = Some("Usage authentication failed (401)".into());
        receive(&mut app, vec![error]);
        assert!(header(&app).contains("usage fetch needs login"));
        assert!(overview(&app).is_empty());
        receive(&mut app, vec![]);
        assert!(!header(&app).contains("75% left"));
        assert!(overview(&app).is_empty());
    });
}

#[test]
fn remote_oauth_identity_is_hydrated_without_a_saved_route_or_shared_email() {
    with_temp_jcode_home(|| {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        for kind in ["history", "model_changed"] {
            let mut app = create_test_app();
            app.is_remote = true;
            app.session.route_api_method = None;
            let mut remote = crate::tui::backend::RemoteConnection::dummy();
            for label in [Some("solosystems"), Some("personal"), None] {
                let event = serde_json::from_value(serde_json::json!({
                    "type": kind,
                    "id": 0,
                    "session_id": "quota-identity-test",
                    "messages": [],
                    "model": "gpt-6.1-sol",
                    "provider_model": "gpt-6.1-sol",
                    "provider_name": "OpenAI",
                    "provider_oauth_account_label": label
                }))
                .unwrap();
                app.handle_server_event(event, &mut remote);
                assert_eq!(app.remote_provider_oauth_account_label.as_deref(), label);
                assert_eq!(
                    crate::tui::TuiState::startup_oauth_account_label(&app).as_deref(),
                    label
                );
                assert!(app.remote_provider_oauth_email.is_none());
                assert!(app.session.route_api_method.is_none());
            }
        }
    });
}

fn provisional_facts_app(model: &str) -> App {
    let mut app = create_test_app();
    app.is_remote = true;
    app.remote_provider_name = Some("Claude".to_string());
    app.remote_provider_model = Some(model.to_string());
    app.remote_reasoning_effort = Some("medium".to_string());
    app.remote_resolved_credential = Some(jcode_provider_core::ResolvedCredential::Oauth);
    app.set_context_limit_and_sync_budget(1_000_000);
    app.remote_session_facts_provisional = true;
    app
}

const HOSTED_IDENTITY_MODEL: &str = "gpt-6.3-astra";

fn serverless_identity_event(id: u64, label: Option<&str>) -> crate::protocol::ServerEvent {
    use jcode_provider_core::ResolvedCredential;
    crate::protocol::ServerEvent::ModelChanged {
        id,
        model: HOSTED_IDENTITY_MODEL.into(),
        provider_name: Some("serverless".into()),
        error: None,
        provider_oauth_email: None,
        provider_oauth_account_label: label.map(str::to_owned),
        resolved_credential: Some(if label.is_some() {
            ResolvedCredential::Oauth
        } else {
            ResolvedCredential::ApiKey
        }),
        reasoning_effort: None,
        context_window: None,
        route_selection: None,
    }
}

#[test]
fn provisional_session_facts_render_like_the_settled_line() {
    // The seeded facts must produce the same overscroll facts History would:
    // the server-resolved window, the credential chip, and the effort.
    let app = provisional_facts_app("claude-opus-5-5");
    let data = crate::tui::TuiState::info_widget_data(&app);
    assert_eq!(data.context_limit, Some(1_000_000));
    assert_eq!(data.reasoning_effort.as_deref(), Some("medium"));
    assert_eq!(
        data.auth_method,
        crate::tui::info_widget::AuthMethod::AnthropicOAuth
    );
}

#[test]
fn resume_model_changed_over_provisional_facts_is_not_announced() {
    let mut app = provisional_facts_app("claude-opus-5-5");
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    let before = app.display_messages.len();

    app.handle_server_event(
        crate::protocol::ServerEvent::ModelChanged {
route_selection: None,
            context_window: Some(1_000_000),
            id: 0,
            model: "claude-opus-5-5".to_string(),
            provider_name: Some("Claude".to_string()),
            error: None,
            provider_oauth_email: None,
            provider_oauth_account_label: None,
            resolved_credential: Some(jcode_provider_core::ResolvedCredential::Oauth),
            reasoning_effort: Some("medium".to_string()),
        },
        &mut remote,
    );

    assert!(!app.remote_session_facts_provisional);
    assert_eq!(app.context_limit, 1_000_000);
    assert_eq!(
        app.display_messages.len(),
        before,
        "confirming the hinted model must not print a 'Switched to model' line"
    );
}

#[test]
fn model_changed_after_facts_are_confirmed_is_announced() {
    let mut app = provisional_facts_app("claude-opus-5-5");
    app.remote_session_facts_provisional = false;
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    let before = app.display_messages.len();

    app.handle_server_event(
        crate::protocol::ServerEvent::ModelChanged {
route_selection: None,
            context_window: Some(200_000),
            id: 0,
            model: "claude-sonnet-4".to_string(),
            provider_name: Some("Claude".to_string()),
            error: None,
            provider_oauth_email: None,
            provider_oauth_account_label: None,
            resolved_credential: None,
            reasoning_effort: None,
        },
        &mut remote,
    );

    assert_eq!(app.display_messages.len(), before + 1);
    assert_eq!(app.context_limit, 200_000);
}

#[test]
fn configured_route_seeds_first_frame_facts_without_a_hint() {
    // No remembered hint (first launch, or the hint described another model):
    // the configured route alone fixes the provider, the pinned credential,
    // and the static window of a known model. Before, the raw route id leaked
    // into the status line as `Oauth:claude Opus 5.5` next to a 200k window.
    let _guard = crate::storage::lock_test_env();
    let prev = jcode_env::var_os("JCODE_MODEL");
    crate::env::set_var("JCODE_MODEL", "claude-oauth:claude-opus-5-5");
    let mut app = create_test_app();
    app.is_remote = true;
    app.remote_provider_model = None;
    app.remote_provider_name = None;
    app.apply_configured_route_facts();
    match prev {
        Some(v) => crate::env::set_var("JCODE_MODEL", v),
        None => crate::env::remove_var("JCODE_MODEL"),
    }

    assert_eq!(
        app.remote_provider_model.as_deref(),
        Some("claude-opus-5-5")
    );
    assert_eq!(app.remote_provider_name.as_deref(), Some("claude"));
    assert_eq!(app.context_limit, 1_000_000);
    assert_eq!(
        app.remote_resolved_credential,
        Some(jcode_provider_core::ResolvedCredential::Oauth)
    );
    assert!(app.remote_session_facts_provisional);
    let data = crate::tui::TuiState::info_widget_data(&app);
    assert_eq!(
        data.auth_method,
        crate::tui::info_widget::AuthMethod::AnthropicOAuth
    );
}

#[test]
fn new_session_route_facts_ignore_ambient_active_provider_env() {
    // A client launched from inside another jcode (or after an earlier test
    // activated a provider) inherits `JCODE_ACTIVE_PROVIDER`. That must not
    // outrank the configured `JCODE_PROVIDER` for a brand-new session.
    let _guard = crate::storage::lock_test_env();
    let saved: Vec<_> = ["JCODE_MODEL", "JCODE_PROVIDER", "JCODE_ACTIVE_PROVIDER"]
        .into_iter()
        .map(|key| (key, jcode_env::var_os(key)))
        .collect();
    crate::env::set_var("JCODE_MODEL", "gpt-5.4");
    crate::env::set_var("JCODE_PROVIDER", "openai");
    crate::env::set_var("JCODE_ACTIVE_PROVIDER", "copilot");

    let app = App::new_for_remote(None);
    let provider = crate::tui::TuiState::provider_name(&app);

    for (key, value) in saved {
        match value {
            Some(value) => crate::env::set_var(key, value),
            None => crate::env::remove_var(key),
        }
    }
    assert_eq!(provider, "openai");
}

include!("remote_header_hint_facts/account_acknowledgements.rs");
include!("remote_header_hint_facts/serverless_live_identity.rs");
include!("remote_header_hint_facts/serverless_identity_lifecycle.rs");

// Purpose: Check account binding, independent quota windows and local resolved login selection.
// Invariants: Missing remote snapshots never borrow a global login or invent a reset time.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tui_state_sidebar_usage_tests.rs
// ├── crates/jcode-base/src/usage/model.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-message-types/src/conversation.rs
// ├── crates/jcode-message-types/src/tool_prompt_size.rs
// ├── crates/jcode-protocol/src/wire.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-provider-core/src/account_pin.rs
// ├── crates/jcode-provider-core/src/credentials.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_identity.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_snapshot_policy.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_widget_usage.rs
// ├── crates/jcode-tui/src/tui/app/usage_remote_recovery.rs
// ├── crates/jcode-tui/src/tui/app/window_account.rs
// ├── crates/jcode-tui/src/tui/info_widget_dock.rs
// ├── crates/jcode-tui/src/tui/info_widget_snapshots.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// └── external: tempfile [test]
use super::{
    WidgetProviderKind, WidgetRouteInfo, remote_oauth_widget_usage,
    remote_oauth_widget_usage_for_route,
};
use crate::tui::info_widget::{AuthMethod, UsageProvider};
use crate::usage::AccountUsageSnapshot;

#[test]
fn startup_usage_slot_waits_for_account_binding_even_with_cached_quotas() {
    for runtime_pending in [false, true] {
        for usage_received in [false, true] {
            assert!(!super::startup_usage_slot_pending(
                false,
                runtime_pending,
                usage_received
            ));
            assert_eq!(
                super::startup_usage_slot_pending(true, runtime_pending, usage_received),
                runtime_pending || !usage_received,
            );
        }
    }
}

fn snapshot() -> AccountUsageSnapshot {
    AccountUsageSnapshot {
        additional_windows: Vec::new(),
        label: "solosystems".into(),
        email: None,
        exhausted: false,
        primary_label: Some("5-hour".into()),
        five_hour_ratio: Some(1.0),
        secondary_label: Some("7-day".into()),
        seven_day_ratio: Some(0.0),
        five_hour_resets_at: None,
        seven_day_resets_at: None,
        resets_at: Some("2099-01-01T00:00:00Z".into()),
        error: None,
    }
}

fn providers() -> [(UsageProvider, &'static str); 2] {
    [
        (UsageProvider::Anthropic, "claude-oauth"),
        (UsageProvider::OpenAI, "openai-oauth"),
    ]
}

#[test]
fn local_sidebar_preserves_distinct_reset_windows_and_legacy_remote_primary() {
    let mut usage = snapshot();
    let short = "2099-01-01T01:00:00Z".to_string();
    let weekly = "2099-01-06T00:00:00Z".to_string();
    usage.five_hour_resets_at = Some(short.clone());
    usage.seven_day_resets_at = Some(weekly.clone());
    usage.resets_at = Some(short.clone());
    let info = remote_oauth_widget_usage(UsageProvider::Anthropic, Some(&usage), false, None);
    assert_eq!(info.five_hour_resets_at, Some(short.clone()));
    assert_eq!(info.seven_day_resets_at, Some(weekly.clone()));
    usage.five_hour_resets_at = None;
    usage.resets_at = Some(weekly.clone());
    let info = remote_oauth_widget_usage(UsageProvider::Anthropic, Some(&usage), false, None);
    assert_eq!(info.five_hour_resets_at, None);
    assert_eq!(info.seven_day_resets_at, Some(weekly));
    usage.seven_day_resets_at = None;
    usage.resets_at = Some(short.clone());
    let info = remote_oauth_widget_usage(UsageProvider::Anthropic, Some(&usage), false, None);
    assert_eq!(info.five_hour_resets_at, Some(short));
    assert_eq!(info.seven_day_resets_at, None);
}

#[test]
fn remote_sidebar_usage_renders_both_window_countdowns() {
    let mut usage = snapshot();
    let now = chrono::Utc::now();
    usage.five_hour_ratio = Some(0.4);
    usage.seven_day_ratio = Some(1.0);
    usage.five_hour_resets_at = Some((now + chrono::Duration::minutes(126)).to_rfc3339());
    usage.seven_day_resets_at =
        Some((now + chrono::Duration::hours(85) + chrono::Duration::minutes(30)).to_rfc3339());
    for (provider, _) in providers() {
        let info = remote_oauth_widget_usage(provider, Some(&usage), false, None);
        let rows = crate::tui::info_widget::compact_usage_rows(&info, 38, false);
        assert!(rows[1].to_string().contains("60% left · 2h"));
        assert!(rows[2].to_string().contains("0% left · 3d 13h"));
        assert!(rows.iter().all(|row| row.width() <= 38));
    }
}

#[test]
fn remote_sidebar_usage_uses_daemon_label_without_saved_route() {
    for (provider, method) in providers() {
        let stale_route = format!("{method}@stale-personal-account");
        for route in [None, Some(stale_route.as_str())] {
            let info = remote_oauth_widget_usage_for_route(
                provider,
                route,
                Some("solosystems"),
                false,
                None,
                |label| {
                    assert_eq!(label, "solosystems");
                    Some(snapshot())
                },
            );
            assert_eq!(info.provider, provider);
            assert!(info.available);
            assert_eq!(info.five_hour, 1.0);
        }
    }
}

#[test]
fn remote_sidebar_usage_uses_bound_label_not_global_account() {
    for (provider, method) in providers() {
        let route = format!("{method}@solosystems");
        let info = remote_oauth_widget_usage_for_route(
            provider,
            Some(&route),
            None,
            false,
            Some(42.0),
            |label| {
                assert_eq!(label, "solosystems");
                Some(snapshot())
            },
        );
        assert_eq!(info.provider, provider);
        assert!(info.available);
        assert_eq!(info.primary_limit_label.as_deref(), Some("5-hour"));
        assert_eq!(info.five_hour, 1.0);
        assert_eq!(info.seven_day, 0.0);
        assert_eq!(info.output_tps, Some(42.0));
        assert_eq!(info.five_hour_resets_at, snapshot().resets_at);
        assert!(info.seven_day_resets_at.is_none());
    }
}

#[test]
fn remote_sidebar_usage_without_bound_account_never_looks_up_global_usage() {
    for (provider, method) in providers() {
        for route in [
            None,
            Some(method),
            Some("anthropic-api-key"),
            Some("openai-api-key"),
        ] {
            for label in [None, Some(""), Some("bad\nlabel")] {
                let info = remote_oauth_widget_usage_for_route(
                    provider,
                    route,
                    label,
                    false,
                    Some(42.0),
                    |_| panic!("unbound route must not look up another account"),
                );
                assert_eq!(info.provider, provider);
                assert!(!info.available);
                assert!(!info.limit_reached);
                assert_eq!(info.output_tps, Some(42.0));
                assert!(info.primary_limit_label.is_none());
                assert!(info.secondary_limit_label.is_none());
                assert!(info.five_hour_resets_at.is_none());
                assert!(info.seven_day_resets_at.is_none());
            }
        }
    }
}

#[test]
fn remote_sidebar_usage_missing_daemon_account_does_not_retry_saved_route() {
    for (provider, method) in providers() {
        let route = format!("{method}@stale-personal-account");
        let info = remote_oauth_widget_usage_for_route(
            provider,
            Some(&route),
            Some("missing-daemon-account"),
            false,
            None,
            |label| {
                assert_eq!(label, "missing-daemon-account");
                None
            },
        );
        assert!(!info.available);
        assert!(!info.limit_reached);
        assert!(info.primary_limit_label.is_none());
        assert!(info.secondary_limit_label.is_none());
    }
}

#[test]
fn remote_sidebar_usage_preserves_weekly_only_and_unavailable_snapshots() {
    for (provider, _) in providers() {
        let mut usage = snapshot();
        usage.five_hour_ratio = None;
        usage.primary_label = None;
        let info = remote_oauth_widget_usage(provider, Some(&usage), false, None);
        assert!(info.available);
        assert!(info.primary_limit_label.is_none());
        assert_eq!(info.secondary_limit_label.as_deref(), Some("7-day"));
        assert_eq!(info.seven_day, 0.0);
        assert_eq!(info.seven_day_resets_at, usage.resets_at);
        for error in ["HTTP 429", "HTTP 401", "connection failed"] {
            usage.error = Some(error.into());
            let info = remote_oauth_widget_usage(provider, Some(&usage), false, None);
            assert!(!info.available);
            assert!(
                !info.limit_reached,
                "a fetch failure is not a quota rejection"
            );
        }
        let missing = remote_oauth_widget_usage(provider, None, true, None);
        assert!(!missing.available);
        assert!(missing.limit_reached);
    }
}

#[test]
fn remote_sidebar_usage_does_not_invent_missing_windows_or_resets() {
    for (provider, _) in providers() {
        let mut usage = snapshot();
        usage.five_hour_ratio = None;
        usage.seven_day_ratio = None;
        let info = remote_oauth_widget_usage(provider, Some(&usage), false, None);
        assert!(!info.available);
        assert!(info.primary_limit_label.is_none());
        assert!(info.secondary_limit_label.is_none());
        assert!(info.five_hour_resets_at.is_none());
        assert!(info.seven_day_resets_at.is_none());
    }
}

#[test]
fn remote_anthropic_widget_missing_usage_never_falls_back_to_local_getter() {
    let mut app = super::super::tests::create_test_app();
    let route = WidgetRouteInfo {
        provider: WidgetProviderKind::Anthropic,
        is_remote: true,
    };
    for label in [None, Some("remote-anthropic-missing-snapshot-test")] {
        app.remote_provider_oauth_account_label = label.map(str::to_string);
        app.session.route_api_method = Some("claude-oauth".into());
        let info = app
            .widget_usage_info(route, AuthMethod::AnthropicOAuth)
            .unwrap();
        assert_eq!(info.provider, UsageProvider::Anthropic);
        assert!(!info.available);
        assert!(!info.limit_reached);
        assert!(info.primary_limit_label.is_none());
        assert!(info.secondary_limit_label.is_none());
        assert!(info.five_hour_resets_at.is_none());
        assert!(info.seven_day_resets_at.is_none());
    }
    assert!(app.widget_usage_info(route, AuthMethod::Unknown).is_none());
    let api = app
        .widget_usage_info(route, AuthMethod::AnthropicApiKey)
        .unwrap();
    assert_eq!(api.provider, UsageProvider::CostBased);
}

#[test]
fn sidebar_switches_account_identity_and_usage_with_daemon_binding() {
    use crate::protocol::{ServerEvent, SessionAccountInfo};
    use crate::tui::TuiState;

    // Other TUI tests can replace the process-wide daemon usage mirror.
    const WORKER: &str = "JCODE_SIDEBAR_ACCOUNT_USAGE_TEST_WORKER";
    if jcode_env::var_os(WORKER).is_none() {
        let home = tempfile::tempdir().unwrap();
        let module = module_path!().split_once("::").unwrap().1;
        let test =
            format!("{module}::sidebar_switches_account_identity_and_usage_with_daemon_binding");
        let output = jcode_env::command(std::env::current_exe().unwrap())
            .args(["--exact", &test, "--nocapture"])
            .env(WORKER, "1")
            .env("JCODE_HOME", home.path())
            .env("TMPDIR", home.path())
            .env("JCODE_TEST_SESSION", "1")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "{stdout}{stderr}"
        );
        return;
    }

    let mut app = super::super::tests::create_test_app();
    app.is_remote = true;
    app.remote_provider_name = Some("Anthropic".into());
    app.remote_provider_model = Some("claude-sonnet-4-6".into());
    app.remote_resolved_credential = Some(jcode_provider_core::ResolvedCredential::Oauth);
    app.window_accounts = vec![SessionAccountInfo {
        provider: "claude".into(),
        label: Some("personal".into()),
        pinned: true,
        is_default: true,
        home: None,
    }];
    let account = |label: &str, ratio, error: Option<&str>| crate::protocol::AccountUsageSnapshot {
        label: label.into(),
        email: None,
        exhausted: false,
        primary_label: Some("5h".into()),
        five_hour_ratio: Some(ratio),
        secondary_label: Some("7d".into()),
        seven_day_ratio: Some(ratio / 2.0),
        five_hour_resets_at: None,
        seven_day_resets_at: None,
        resets_at: None,
        error: error.map(str::to_string),
        additional_windows: Vec::new(),
        banked_resets: None,
        banked_expires_at: None,
        banked_next_at: None,
    };
    app.apply_remote_account_usage(ServerEvent::AccountUsage {
        id: 1,
        anthropic: vec![
            account("personal", 0.1, None),
            account("work", 0.8, None),
            account("throttled", 0.6, Some("HTTP 429")),
        ],
        openai: Vec::new(),
        recoveries: Vec::new(),
        cli_accounts: Vec::new(),
    });
    for (label, ratio) in [("personal", 0.1), ("work", 0.8)] {
        app.remote_provider_oauth_account_label = Some(label.into());
        let data = app.info_widget_data();
        assert_eq!(data.window_account.as_ref().unwrap().label, label);
        assert_eq!(data.usage_info.as_ref().unwrap().five_hour, ratio);
        let text = crate::tui::info_widget::dock_text_lines(&data, 46).join("\n");
        assert!(text.contains(&format!("Account {label}")), "{text}");
        if label == "work" {
            assert!(!data.window_account.as_ref().unwrap().is_default);
            assert!(text.contains("20% left"), "{text}");
            assert!(!text.contains("90% left"), "{text}");
        }
    }

    app.remote_provider_name = Some("Claude Code".into());
    app.remote_resolved_credential = None;
    for (label, stale, five_hour, weekly) in [
        ("work", false, "20% left", "60% left"),
        ("throttled", true, "40% left", "70% left"),
    ] {
        app.remote_provider_oauth_account_label = Some(label.into());
        let data = app.info_widget_data();
        let info = data.usage_info.as_ref().unwrap();
        assert_eq!(info.available, !stale);
        assert_eq!(info.stale, stale);
        let text = crate::tui::info_widget::dock_text_lines(&data, 38).join("\n");
        assert!(text.contains("claude code"), "{text}");
        assert!(text.contains(&format!("Account {label}")), "{text}");
        assert_eq!(text.contains("(stale)"), stale, "{text}");
        assert!(text.contains(five_hour), "{text}");
        assert!(text.contains(weekly), "{text}");
        assert!(!text.contains("90% left"), "{text}");
    }
}

#[derive(Clone)]
struct LocalAccountProvider;

#[async_trait::async_trait]
impl crate::provider::Provider for LocalAccountProvider {
    async fn complete(
        &self,
        _: &[crate::message::Message],
        _: &[crate::message::ToolDefinition],
        _: &str,
        _: Option<&str>,
    ) -> anyhow::Result<crate::provider::EventStream> {
        unreachable!("rendering must not issue a completion")
    }
    fn name(&self) -> &str {
        "anthropic"
    }
    fn active_explicit_credential(&self) -> Option<jcode_provider_core::ResolvedCredential> {
        Some(jcode_provider_core::ResolvedCredential::Oauth)
    }
    fn account_pin(
        &self,
        _: jcode_provider_core::AccountProviderKind,
    ) -> Option<jcode_provider_core::AccountPin> {
        Some(jcode_provider_core::AccountPin::new("home", None))
    }
    fn resolved_account_label(
        &self,
        _: jcode_provider_core::AccountProviderKind,
    ) -> Option<String> {
        Some("current-after-failover".into())
    }
    fn fork(&self) -> std::sync::Arc<dyn crate::provider::Provider> {
        std::sync::Arc::new(self.clone())
    }
}

#[test]
fn local_sidebar_account_uses_resolved_login_instead_of_the_home_pin() {
    let mut app = super::super::tests::create_test_app();
    app.provider = std::sync::Arc::new(LocalAccountProvider);
    let account = app
        .widget_window_account(AuthMethod::AnthropicOAuth)
        .unwrap();
    assert_eq!(account.label, "current-after-failover");
    assert!(!account.pinned);
    assert!(!account.is_default);
    let route = WidgetRouteInfo {
        provider: WidgetProviderKind::Anthropic,
        is_remote: false,
    };
    let info = app
        .widget_usage_info(route, AuthMethod::AnthropicOAuth)
        .unwrap();
    assert!(
        !info.available,
        "must not borrow the global or home login's quota"
    );
}

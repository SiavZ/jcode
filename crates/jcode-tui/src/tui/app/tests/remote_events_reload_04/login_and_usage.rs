// Purpose: Check login handlers, context limits and credential-dependent usage displays.
// Invariants: Preserve the selected profile and avoid reporting empty OAuth usage as fetched data.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/login_and_usage.rs
// ├── crates/jcode-base/src/auth/gemini.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-core/src/credentials.rs
// ├── crates/jcode-tui/src/tui/app/auth/providers.rs
// ├── crates/jcode-tui/src/tui/app/auth_types.rs
// ├── crates/jcode-tui/src/tui/app/model_context_budget.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_02.rs
// ├── crates/jcode-tui/src/tui/info_widget_dock.rs
// ├── crates/jcode-tui/src/tui/info_widget_snapshots.rs
// ├── crates/jcode-tui/src/tui/panel_state.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── external: serde_json [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[test]
fn test_openai_compatible_login_preserves_profile_for_runtime_activation() {
    let mut app = create_test_app();

    app.start_login_provider(crate::provider_catalog::ZAI_LOGIN_PROVIDER);

    match app.pending_login {
        Some(crate::tui::app::PendingLogin::ApiKeyProfile {
            provider,
            openai_compatible_profile: Some(profile),
            ..
        }) => {
            assert_eq!(provider, "Z.AI");
            assert_eq!(profile.id, crate::provider_catalog::ZAI_PROFILE.id);
        }
        ref other => panic!("unexpected pending login state: {other:?}"),
    }
}

#[test]
fn test_tui_login_providers_have_real_tui_handlers() {
    let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
    let _guard = runtime.enter();
    let unsupported_needles = [
        "CLI-only",
        "only available from the CLI",
        "currently CLI-only",
    ];

    for provider in crate::provider_catalog::tui_login_providers() {
        let mut app = create_test_app();

        app.start_login_provider(provider);

        let rendered_messages = app
            .display_messages()
            .iter()
            .map(|message| message.content.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        for needle in unsupported_needles {
            assert!(
                !rendered_messages.contains(needle),
                "TUI-visible login provider `{}` emitted unsupported surface message `{}`: {}",
                provider.id,
                needle,
                rendered_messages
            );
        }
    }
}

#[test]
fn test_tui_grok_build_login_starts_managed_oauth_flow() {
    let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
    let _guard = runtime.enter();
    let mut app = create_test_app();

    app.start_login_provider(crate::provider_catalog::GROK_BUILD_LOGIN_PROVIDER);

    assert!(matches!(app.pending_login, Some(PendingLogin::GrokBuild)));
    let rendered = app
        .display_messages()
        .iter()
        .map(|message| message.content.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(rendered.contains("Grok Build login: requesting xAI device code"));
    assert!(rendered.contains("Type /cancel to abort."));
    assert!(!rendered.contains("run `jcode login"));
}

#[test]
fn test_info_widget_remote_openai_uses_remote_provider_for_usage_and_context() {
    with_temp_jcode_home(|| {
        let _context_cache = crate::provider::models::ContextLimitCacheGuardForTests::new();
        let mut app = create_test_app();
        app.is_remote = true;
        app.remote_provider_name = Some("OpenAI".to_string());
        app.remote_provider_model = Some("gpt-5.4".to_string());
        app.remote_resolved_credential = Some(jcode_provider_core::ResolvedCredential::Oauth);
        app.update_context_limit_for_model("gpt-5.4", None);

        let data = crate::tui::TuiState::info_widget_data(&app);

        assert_eq!(data.provider_name.as_deref(), Some("OpenAI"));
        assert_eq!(data.model.as_deref(), Some("gpt-5.4"));
        assert_eq!(data.context_limit, Some(1_000_000));
        assert_eq!(
            data.auth_method,
            crate::tui::info_widget::AuthMethod::OpenAIOAuth
        );
        assert_eq!(
            data.usage_info.as_ref().map(|info| info.provider),
            Some(crate::tui::info_widget::UsageProvider::OpenAI)
        );
    });
}

#[test]
fn test_remote_context_limit_survives_a_later_local_re_derivation() {
    // The server resolves the window for a model chosen server-side and sends
    // it on attach. The startup and model-switch paths then call
    // update_context_limit_for_model with None, which for a model absent from
    // the static catalog fell through to the client's inert provider and the
    // generic 200_000 default, overwriting a correct 1M value. Measured on
    // stealth/space-bunny-alpha@Stealth: the panel showed 200000 while the
    // route carried 1000000.
    let mut app = create_test_app();
    app.is_remote = true;
    app.remote_provider_name = Some("OpenRouter".to_string());
    app.remote_provider_model = Some("stealth/space-bunny-alpha@Stealth".to_string());

    app.update_context_limit_for_model("stealth/space-bunny-alpha@Stealth", Some(1_000_000));
    assert_eq!(
        app.context_limit, 1_000_000,
        "server window must be adopted"
    );

    // A later local re-derivation must not undo it.
    app.update_context_limit_for_model("stealth/space-bunny-alpha@Stealth", None);
    assert_eq!(
        app.context_limit, 1_000_000,
        "a None call must not downgrade the window the server already reported"
    );

    let data = crate::tui::TuiState::info_widget_data(&app);
    assert_eq!(data.context_limit, Some(1_000_000));

    // The compaction budget has to move with it, or a 1M route keeps triggering
    // compaction about five times too early.
    let compaction = app.registry.compaction();
    if let Ok(manager) = compaction.try_read() {
        assert_eq!(manager.token_budget(), 1_000_000);
    }
}

#[test]
fn test_info_widget_remote_model_falls_back_to_model_provider_detection() {
    with_temp_jcode_home(|| {
        let _context_cache = crate::provider::models::ContextLimitCacheGuardForTests::new();
        let mut app = create_test_app();
        app.is_remote = true;
        app.remote_provider_model = Some("gpt-5.4".to_string());
        app.update_context_limit_for_model("gpt-5.4", None);

        let data = crate::tui::TuiState::info_widget_data(&app);

        assert_eq!(data.context_limit, Some(1_000_000));
        assert_eq!(
            data.auth_method,
            crate::tui::info_widget::AuthMethod::Unknown
        );
        assert!(
            data.usage_info.is_none(),
            "provider/model detection alone must not guess subscription billing"
        );
    });
}

#[test]
fn test_info_widget_remote_opencode_shows_cost_based_usage() {
    let mut app = create_test_app();
    app.is_remote = true;
    app.remote_provider_name = Some("opencode".to_string());
    app.remote_provider_model = Some("qwen3-coder".to_string());
    app.token_accounting.total_input_tokens = 12_000;
    app.token_accounting.total_output_tokens = 3_400;

    let data = crate::tui::TuiState::info_widget_data(&app);

    assert_eq!(data.provider_name.as_deref(), Some("opencode"));
    let usage = data.usage_info.as_ref().expect("opencode usage info");
    assert_eq!(
        usage.provider,
        crate::tui::info_widget::UsageProvider::CostBased
    );
    assert!(!usage.available, "tokens alone are not a price");
    assert_eq!(usage.input_tokens, 12_000);
    assert_eq!(usage.output_tokens, 3_400);
}

#[test]
fn test_info_widget_remote_anthropic_api_key_shows_cost_based_usage() {
    // Remote Anthropic sessions billed via API key (server resolves
    // ResolvedCredential::ApiKey) should display cost-based usage instead of
    // subscription bars, mirroring local behavior. OAuth subscription sessions
    // (server resolves ResolvedCredential::Oauth) keep the subscription usage
    // provider.
    let mut app = create_test_app();
    app.is_remote = true;
    app.remote_provider_name = Some("Claude".to_string());
    app.remote_provider_model = Some("claude-sonnet-4-20250514".to_string());
    app.remote_resolved_credential = Some(jcode_provider_core::ResolvedCredential::ApiKey);
    app.token_accounting.total_input_tokens = 12_000;
    app.token_accounting.total_output_tokens = 3_400;

    let data = crate::tui::TuiState::info_widget_data(&app);
    assert_eq!(
        data.auth_method,
        crate::tui::info_widget::AuthMethod::AnthropicApiKey
    );
    let usage = data
        .usage_info
        .as_ref()
        .expect("remote anthropic api-key usage info");
    assert_eq!(
        usage.provider,
        crate::tui::info_widget::UsageProvider::CostBased
    );
    assert_eq!(usage.input_tokens, 12_000);
    assert_eq!(usage.output_tokens, 3_400);

    // OAuth subscription keeps subscription bars; the server now reports the
    // resolved credential directly, so the widget reflects AnthropicOAuth.
    app.remote_resolved_credential = Some(jcode_provider_core::ResolvedCredential::Oauth);
    let data = crate::tui::TuiState::info_widget_data(&app);
    assert_eq!(
        data.auth_method,
        crate::tui::info_widget::AuthMethod::AnthropicOAuth
    );
    assert_eq!(
        data.usage_info.as_ref().map(|info| info.provider),
        Some(crate::tui::info_widget::UsageProvider::Anthropic)
    );
}

/// Before the first Anthropic usage fetch lands, the usage state is an empty
/// default (0% used, no error). The widget must not treat that as data: it
/// used to flash "100% left" for both limits at startup.
#[test]
fn test_info_widget_anthropic_oauth_usage_waits_for_first_fetch() {
    let mut app = create_test_app();
    app.is_remote = true;
    app.remote_provider_name = Some("Claude".to_string());
    app.remote_provider_model = Some("claude-sonnet-4-20250514".to_string());
    app.remote_resolved_credential = Some(jcode_provider_core::ResolvedCredential::Oauth);

    let data = crate::tui::TuiState::info_widget_data(&app);
    let usage = data.usage_info.as_ref().expect("anthropic usage info");
    assert!(
        !usage.available,
        "unfetched usage must not render as limits: 5h={} 7d={}",
        usage.five_hour, usage.seven_day
    );
    let text = crate::tui::info_widget::dock_text_lines(&data, 44).join("\n");
    assert!(
        !text.contains("100% left"),
        "startup must not claim full limits:\n{text}"
    );
}

#[test]
fn test_info_widget_remote_openai_billing_follows_resolved_credential() {
    let mut app = create_test_app();
    app.is_remote = true;
    app.remote_provider_name = Some("OpenAI".to_string());
    app.remote_provider_model = Some("gpt-5.4".to_string());
    app.token_accounting.total_input_tokens = 12_000;
    app.token_accounting.total_output_tokens = 3_400;

    app.remote_resolved_credential = Some(jcode_provider_core::ResolvedCredential::ApiKey);
    let data = crate::tui::TuiState::info_widget_data(&app);
    assert_eq!(
        data.auth_method,
        crate::tui::info_widget::AuthMethod::OpenAIApiKey
    );
    let usage = data.usage_info.as_ref().expect("OpenAI API cost info");
    assert_eq!(
        usage.provider,
        crate::tui::info_widget::UsageProvider::CostBased
    );
    assert_eq!(usage.input_tokens, 12_000);
    assert_eq!(usage.output_tokens, 3_400);

    app.remote_resolved_credential = Some(jcode_provider_core::ResolvedCredential::Oauth);
    let data = crate::tui::TuiState::info_widget_data(&app);
    assert_eq!(
        data.auth_method,
        crate::tui::info_widget::AuthMethod::OpenAIOAuth
    );
    assert_eq!(
        data.usage_info.as_ref().map(|usage| usage.provider),
        Some(crate::tui::info_widget::UsageProvider::OpenAI)
    );

    app.remote_resolved_credential = None;
    app.session.route_api_method = None;
    let data = crate::tui::TuiState::info_widget_data(&app);
    assert_eq!(
        data.auth_method,
        crate::tui::info_widget::AuthMethod::Unknown
    );
    assert!(data.usage_info.is_none());
}

#[test]
fn test_info_widget_remote_openai_uses_explicit_route_when_credential_is_missing() {
    let mut app = create_test_app();
    app.is_remote = true;
    app.remote_provider_name = Some("OpenAI".to_string());
    app.remote_provider_model = Some("gpt-5.4".to_string());
    app.remote_resolved_credential = None;

    app.session.route_api_method = Some("openai-api-key".to_string());
    let data = crate::tui::TuiState::info_widget_data(&app);
    assert_eq!(
        data.auth_method,
        crate::tui::info_widget::AuthMethod::OpenAIApiKey
    );
    assert_eq!(
        data.usage_info.as_ref().map(|usage| usage.provider),
        Some(crate::tui::info_widget::UsageProvider::CostBased)
    );

    app.session.route_api_method = Some("openai-oauth".to_string());
    let data = crate::tui::TuiState::info_widget_data(&app);
    assert_eq!(
        data.auth_method,
        crate::tui::info_widget::AuthMethod::OpenAIOAuth
    );
    assert_eq!(
        data.usage_info.as_ref().map(|usage| usage.provider),
        Some(crate::tui::info_widget::UsageProvider::OpenAI)
    );
}

#[test]
fn test_info_widget_local_gemini_shows_oauth_auth_method() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().expect("create temp dir");
    let prev_home = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", temp.path());

    let path = crate::auth::gemini::tokens_path().expect("gemini tokens path");
    crate::storage::write_json_secret(
        &path,
        &serde_json::json!({
            "access_token": "at-123",
            "refresh_token": "rt-456",
            "expires_at": 4102444800000i64,
            "email": "user@example.com"
        }),
    )
    .expect("write gemini tokens");
    crate::auth::AuthStatus::invalidate_cache();

    let app = create_gemini_test_app();
    let data = crate::tui::TuiState::info_widget_data(&app);

    assert_eq!(data.provider_name.as_deref(), Some("gemini"));
    assert_eq!(data.model.as_deref(), Some("gemini-2.5-pro"));
    assert_eq!(
        data.auth_method,
        crate::tui::info_widget::AuthMethod::GeminiOAuth
    );
    assert!(data.usage_info.is_none());

    if let Some(prev_home) = prev_home {
        crate::env::set_var("JCODE_HOME", prev_home);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
    crate::auth::AuthStatus::invalidate_cache();
}

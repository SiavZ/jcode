// Purpose: Build synthetic routes and exercise environment synchronization, catalog identity and first-run defaults.
// Invariants: Restore environment variables under the test lock and keep typed provider identity ahead of legacy hints.
// Outbound module/file tree:
// crates/jcode-base/src/auth/lifecycle_tests/mod.rs
// ├── crates/jcode-base/src/auth/lifecycle.rs
// ├── crates/jcode-base/src/auth/lifecycle/identity.rs
// ├── crates/jcode-base/src/auth/lifecycle/selection.rs
// ├── crates/jcode-base/src/auth/lifecycle/types.rs
// ├── crates/jcode-base/src/auth/lifecycle_activation.rs
// ├── crates/jcode-base/src/auth/lifecycle_tests/activation_matrix.rs
// ├── crates/jcode-base/src/auth/lifecycle_tests/ranking.rs
// ├── crates/jcode-base/src/auth/lifecycle_tests/selection.rs
// ├── crates/jcode-base/src/auth/status_cache.rs
// ├── crates/jcode-base/src/auth/status_types.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/provider/cursor.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// └── external: std [test]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/lifecycle_tests/mod.rs
// ├── crates/jcode-base/src/auth/lifecycle.rs
// ├── crates/jcode-base/src/auth/lifecycle_tests/activation_matrix.rs
// ├── crates/jcode-base/src/auth/lifecycle_tests/ranking.rs
// ├── crates/jcode-base/src/auth/lifecycle_tests/ranking/defaults.rs
// ├── crates/jcode-base/src/auth/lifecycle_tests/ranking/providers.rs
// └── crates/jcode-base/src/auth/lifecycle_tests/selection.rs
use super::*;
use std::sync::MutexGuard;

mod ranking;

struct EnvGuard {
    _lock: MutexGuard<'static, ()>,
    saved: Vec<(&'static str, Option<String>)>,
}

impl EnvGuard {
    fn new(keys: &[&'static str]) -> Self {
        let lock = crate::storage::lock_test_env();
        let saved = keys
            .iter()
            .map(|key| (*key, jcode_env::var(key).ok()))
            .collect();
        for key in keys {
            crate::env::remove_var(key);
        }
        Self { _lock: lock, saved }
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        for (key, value) in self.saved.drain(..) {
            if let Some(value) = value {
                crate::env::set_var(key, value);
            } else {
                crate::env::remove_var(key);
            }
        }
    }
}

fn route(model: &str, provider: &str, api_method: &str, available: bool) -> ModelRoute {
    ModelRoute {
        catalog_metadata: None,
        model: model.to_string(),
        provider: provider.to_string(),
        api_method: api_method.to_string(),
        available,
        detail: String::new(),
        usage: None,
        cheapness: None,
    }
}

#[test]
fn onboarding_default_selection_follows_global_preference() {
    assert_eq!(onboarding_default_selection(&[]), None);
    assert_eq!(onboarding_default_selection(&["openrouter"]), None);
    assert_eq!(
        onboarding_default_selection(&["gemini", "claude", "openai"]),
        Some((
            "openai".to_string(),
            jcode_provider_core::DEFAULT_OPENAI_MODEL.to_string()
        ))
    );
    assert_eq!(
        onboarding_default_selection(&["gemini", "claude-api"]),
        Some((
            "claude-api".to_string(),
            jcode_provider_core::DEFAULT_CLAUDE_MODEL.to_string()
        ))
    );
    assert_eq!(
        onboarding_default_selection(&["cursor", "gemini"]),
        Some((
            "cursor".to_string(),
            crate::provider::cursor::DEFAULT_MODEL.to_string()
        ))
    );
}

#[test]
fn api_key_login_replaces_stale_process_env_with_saved_file_key() {
    // Issue #453: a server process that inherited a stale ANTHROPIC_API_KEY
    // must start using the key that /login just wrote to anthropic.env.
    let sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().expect("sandbox");
    crate::env::set_var("ANTHROPIC_API_KEY", "stale-inherited-key");
    sandbox
        .write_env_file("anthropic.env", "ANTHROPIC_API_KEY", "fresh-login-key")
        .expect("write env file");

    let mut auth = AuthChanged::new("claude-api");
    auth.credential_source = Some(crate::protocol::AuthCredentialSource::ApiKeyFile);
    auth.auth_method = Some(crate::protocol::AuthMethod::TuiPasteApiKey);
    let _ = activate_auth_change(&AuthActivationRequest::new(None, Some(auth)));

    assert_eq!(
        jcode_env::var("ANTHROPIC_API_KEY").as_deref(),
        Ok("fresh-login-key")
    );
    assert_eq!(
        crate::provider_catalog::load_api_key_from_env_or_config(
            "ANTHROPIC_API_KEY",
            "anthropic.env"
        )
        .as_deref(),
        Some("fresh-login-key"),
        "credential resolution must use the freshly saved key"
    );
}

#[test]
fn api_key_login_invalidates_auth_status_cached_before_activation() {
    let sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().expect("sandbox");
    assert_eq!(
        crate::auth::AuthStatus::check_fast().openrouter,
        crate::auth::AuthState::NotConfigured
    );
    sandbox
        .write_env_file("openrouter.env", "OPENROUTER_API_KEY", "fresh-login-key")
        .expect("write env file");

    let mut auth = AuthChanged::new("openrouter");
    auth.credential_source = Some(crate::protocol::AuthCredentialSource::ApiKeyFile);
    auth.auth_method = Some(crate::protocol::AuthMethod::TuiPasteApiKey);
    let _ = activate_auth_change(&AuthActivationRequest::new(None, Some(auth)));

    assert_eq!(
        crate::auth::AuthStatus::check_fast().openrouter,
        crate::auth::AuthState::Available,
        "catalog refresh must not reuse the pre-activation auth snapshot"
    );
}

#[test]
fn legacy_hint_only_auth_change_still_syncs_saved_file_key() {
    let sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().expect("sandbox");
    crate::env::set_var("ANTHROPIC_API_KEY", "stale-inherited-key");
    sandbox
        .write_env_file("anthropic.env", "ANTHROPIC_API_KEY", "fresh-login-key")
        .expect("write env file");

    let _ = activate_auth_change(&AuthActivationRequest::new(
        Some("anthropic-api".to_string()),
        None,
    ));

    assert_eq!(
        jcode_env::var("ANTHROPIC_API_KEY").as_deref(),
        Ok("fresh-login-key")
    );
}

#[test]
fn oauth_auth_change_does_not_touch_api_key_process_env() {
    let sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().expect("sandbox");
    crate::env::set_var("ANTHROPIC_API_KEY", "env-key-left-alone");
    sandbox
        .write_env_file("anthropic.env", "ANTHROPIC_API_KEY", "file-key")
        .expect("write env file");

    let mut auth = AuthChanged::new("claude-api");
    auth.auth_method = Some(crate::protocol::AuthMethod::OAuthBrowser);
    auth.credential_source = Some(crate::protocol::AuthCredentialSource::OAuthTokenStore);
    let _ = activate_auth_change(&AuthActivationRequest::new(None, Some(auth)));

    assert_eq!(
        jcode_env::var("ANTHROPIC_API_KEY").as_deref(),
        Ok("env-key-left-alone")
    );
}

#[test]
fn direct_auth_catalog_matching_preserves_oauth_vs_api_key_route_identity() {
    for (provider_id, provider_label, matching_provider, matching_method, stale_method) in [
        (
            "claude",
            "Anthropic/Claude",
            "Anthropic",
            "claude-oauth",
            "claude-api",
        ),
        (
            "claude-api",
            "Anthropic API",
            "Anthropic",
            "claude-api",
            "claude-oauth",
        ),
        (
            "openai",
            "OpenAI",
            "OpenAI",
            "openai-oauth",
            "openai-api-key",
        ),
        (
            "openai-api",
            "OpenAI API",
            "OpenAI",
            "openai-api-key",
            "openai-oauth",
        ),
    ] {
        let activation = AuthActivationResult {
            provider_id: Some(provider_id.to_string()),
            provider_label: Some(provider_label.to_string()),
            activated_model: Some("shared-model".to_string()),
            expected_runtime: None,
            expected_catalog_namespace: None,
        };
        let routes = vec![
            route("shared-model", matching_provider, stale_method, true),
            route("shared-model", matching_provider, matching_method, true),
        ];

        let report = validate_catalog_invariants(&activation, Some("shared-model"), &routes);
        assert!(
            report.ok(),
            "{provider_id} should match {matching_method}: {report:?}"
        );
        assert_eq!(report.selectable_provider_routes, 1);
        assert_eq!(
            report.route_sample,
            vec![format!("`shared-model` via {matching_method}")]
        );
        assert_eq!(
            provider_model_to_select_after_auth(&activation, Some("shared-model"), &routes),
            Some("shared-model".to_string()),
            "duplicate model IDs must force a provider-explicit model switch for {provider_id}"
        );
    }
}

#[test]
fn typed_auth_request_provider_id_wins_over_legacy_hint() {
    let request = AuthActivationRequest::new(
        Some("openai".to_string()),
        Some(AuthChanged::new("cerebras")),
    );

    assert_eq!(request.provider_id().as_deref(), Some("cerebras"));
    assert_eq!(
        provider_display_label(request.provider_id().as_deref()).as_deref(),
        Some("Cerebras")
    );
}

#[test]
fn direct_login_provider_ids_are_normalized_with_display_labels() {
    for (hint, normalized, label) in [
        ("claude", "claude", "Anthropic/Claude"),
        ("anthropic", "claude", "Anthropic/Claude"),
        ("anthropic-api", "claude-api", "Anthropic API"),
        ("claude-api", "claude-api", "Anthropic API"),
        ("openai", "openai", "OpenAI"),
        ("openai-key", "openai-api", "OpenAI API"),
        ("openrouter", "openrouter", "OpenRouter"),
        ("subscription", "jcode", "Jcode Subscription"),
        ("grok-build", "grok-build", "Grok Build"),
        ("bedrock", "bedrock", "AWS Bedrock"),
        ("cursor", "cursor", "Cursor"),
        ("copilot", "copilot", "GitHub Copilot"),
        ("gemini", "gemini", "Gemini Code Assist (Cloud)"),
        ("antigravity", "antigravity", "Google (Antigravity)"),
    ] {
        assert_eq!(normalized_auth_provider_id(Some(hint)), Some(normalized));
        assert_eq!(provider_display_label(Some(hint)).as_deref(), Some(label));
    }
}

#[test]
fn every_model_login_provider_has_explicit_lifecycle_normalization() {
    let mut missing = Vec::new();
    for provider in crate::provider_catalog::login_providers() {
        let is_non_model_auth_surface = matches!(
            provider.target,
            crate::provider_catalog::LoginProviderTarget::AutoImport
                | crate::provider_catalog::LoginProviderTarget::Google
        );
        let normalized = normalized_auth_provider_id(Some(provider.id));
        if is_non_model_auth_surface {
            assert!(
                normalized.is_none(),
                "non-model auth provider {} should stay out of model lifecycle normalization",
                provider.id
            );
        } else if normalized.is_none() {
            missing.push(provider.id);
        }
    }

    assert!(
        missing.is_empty(),
        "model login providers missing lifecycle normalization: {:?}",
        missing
    );
}

#[test]
fn grok_build_login_selects_subscription_route_and_preserves_prefix() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().expect("sandbox");
    let activation = activate_auth_change(&AuthActivationRequest::new(
        None,
        Some(AuthChanged::new("grok-build")),
    ));
    assert_eq!(activation.provider_id.as_deref(), Some("grok-build"));
    assert_eq!(activation.provider_label.as_deref(), Some("Grok Build"));
    let routes = vec![
        route("grok-4.6", "xAI", "openrouter", true),
        route("grok-build:grok-4.6", "Grok Build", "grok-build-acp", true),
    ];
    let selected = provider_model_to_select_after_auth(&activation, Some("grok-4.6"), &routes);
    assert_eq!(selected.as_deref(), Some("grok-build:grok-4.6"));
    assert!(validate_catalog_invariants(&activation, selected.as_deref(), &routes).ok());
    for model in ["grok-4.6", "grok-build:grok-4.6"] {
        assert_eq!(
            activation.model_switch_request("OpenRouter", model),
            "grok-build:grok-4.6"
        );
    }
}

#[test]
fn login_does_not_override_configured_default_provider_for_new_sessions() {
    let sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().expect("sandbox");
    std::fs::write(
        sandbox.root().join("config.toml"),
        "[provider]\ndefault_model = \"claude-oauth:claude-opus-5-5\"\ndefault_provider = \"claude-oauth\"\n",
    )
    .expect("write config");
    crate::config::invalidate_config_cache();
    crate::env::set_var("JCODE_RUNTIME_PROVIDER", "claude");
    crate::env::set_var("JCODE_ACTIVE_PROVIDER", "claude");
    crate::env::remove_var("JCODE_INITIAL_PROVIDER_EXPLICIT");

    let activation = activate_auth_change(&AuthActivationRequest::new(
        None,
        Some(AuthChanged::new("openai")),
    ));

    assert_eq!(activation.provider_id.as_deref(), Some("openai"));
    assert_eq!(
        jcode_env::var("JCODE_ACTIVE_PROVIDER").as_deref(),
        Ok("claude"),
        "logging into OpenAI must not retarget the daemon-wide initial provider"
    );
    assert!(jcode_env::var("JCODE_INITIAL_PROVIDER_EXPLICIT").is_err());

    std::fs::remove_file(sandbox.root().join("config.toml")).ok();
    crate::config::invalidate_config_cache();
}

mod activation_matrix;
mod selection;

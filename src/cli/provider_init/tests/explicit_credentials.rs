// Purpose: Check that an explicit provider choice needs its own credentials.
// Invariants: Tests use a temporary home and hold the environment lock.
// Outbound module/file tree:
// src/cli/provider_init/tests/explicit_credentials.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: chrono [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// ├── external: tokio [test]
// ├── external: toml [test]
// └── src/cli/provider_init_tests.rs
use super::*;
use crate::provider_catalog;
use tempfile::TempDir;

#[test]
fn named_anthropic_profiles_only_check_their_selected_credentials() {
    let _guard = lock_env();
    struct Restore(Vec<(&'static str, Option<std::ffi::OsString>)>);
    impl Drop for Restore {
        fn drop(&mut self) {
            for (key, value) in &self.0 {
                match value {
                    Some(value) => crate::env::set_var(key, value),
                    None => crate::env::remove_var(key),
                }
            }
        }
    }
    let _restore = Restore(
        ["JCODE_HOME", "ANTHROPIC_API_KEY", "PROFILE_TEST_KEY"]
            .into_iter()
            .map(|key| (key, jcode_env::var_os(key)))
            .collect(),
    );
    let home = tempfile::tempdir().unwrap();
    crate::env::set_var("JCODE_HOME", home.path());
    crate::env::remove_var("ANTHROPIC_API_KEY");
    let path = auth::external::ExternalAuthSource::OpenCode.path().unwrap();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        &path,
        r#"{"anthropic":{"type":"api","key":"unapproved-key"}}"#,
    )
    .unwrap();
    assert!(
        auth::external::preferred_unconsented_api_key_source_for_env("ANTHROPIC_API_KEY").is_some()
    );
    assert!(ensure_anthropic_api_auth_allowed_for_explicit_choice().is_err());

    let config: crate::config::Config = toml::from_str(
        r#"
        [providers.private]
        type = "anthropic-compatible"
        base_url = "http://localhost:12345/v1"
        api_key_env = "PROFILE_TEST_KEY"
        [providers.local]
        type = "anthropic-compatible"
        base_url = "http://localhost:12346/v1"
        auth = "none"
        [providers.standard]
        type = "anthropic-compatible"
        base_url = "https://api.anthropic.com/v1"
        api_key_env = "ANTHROPIC_API_KEY"
    "#,
    )
    .unwrap();
    crate::env::set_var("PROFILE_TEST_KEY", "profile-key");
    provider_catalog::apply_named_provider_profile_env_from_config("private", &config).unwrap();
    ensure_anthropic_api_auth_allowed_for_explicit_choice().unwrap();
    assert_eq!(
        provider::anthropic::load_anthropic_api_key().unwrap(),
        "profile-key"
    );
    provider_catalog::apply_named_provider_profile_env_from_config("local", &config).unwrap();
    ensure_anthropic_api_auth_allowed_for_explicit_choice().unwrap();
    assert_eq!(provider::anthropic::load_anthropic_api_key().unwrap(), "");
    provider_catalog::apply_named_provider_profile_env_from_config("standard", &config).unwrap();
    assert!(ensure_anthropic_api_auth_allowed_for_explicit_choice().is_err());
}

#[tokio::test(flavor = "multi_thread")]
#[allow(
    clippy::await_holding_lock,
    reason = "test env locks intentionally stay held across provider init to isolate process-global auth env"
)]
async fn explicit_anthropic_api_choice_pins_api_key_over_available_oauth() {
    let _guard = lock_env();
    let dir = TempDir::new().expect("temp dir");
    let keys = [
        "JCODE_HOME",
        "ANTHROPIC_API_KEY",
        "JCODE_RUNTIME_PROVIDER",
        "JCODE_ACTIVE_PROVIDER",
        "JCODE_INITIAL_PROVIDER_EXPLICIT",
    ];
    let saved: Vec<(&str, Option<String>)> = keys
        .iter()
        .map(|key| (*key, jcode_env::var(key).ok()))
        .collect();

    crate::env::set_var("JCODE_HOME", dir.path());
    crate::env::set_var("ANTHROPIC_API_KEY", "sk-ant-api-test");
    for key in [
        "JCODE_RUNTIME_PROVIDER",
        "JCODE_ACTIVE_PROVIDER",
        "JCODE_INITIAL_PROVIDER_EXPLICIT",
    ] {
        crate::env::remove_var(key);
    }
    std::fs::write(
        dir.path().join("auth.json"),
        serde_json::json!({
            "anthropic_accounts": [{
                "label": "primary",
                "access": "oauth-access-token",
                "refresh": "oauth-refresh-token",
                "expires": chrono::Utc::now().timestamp_millis() + 3_600_000,
                "scopes": ["user:inference"]
            }],
            "active_anthropic_account": "primary"
        })
        .to_string(),
    )
    .expect("write competing OAuth credentials");
    crate::config::invalidate_config_cache();
    crate::auth::AuthStatus::invalidate_cache();

    let provider =
        init_provider_for_validation(&ProviderChoice::AnthropicApi, Some("claude-haiku-4-5"))
            .await
            .expect("explicit Anthropic API provider should initialize");

    assert_eq!(provider.active_auth_method_label(), Some("API key"));
    assert_eq!(provider.model(), "claude-haiku-4-5");
    assert_eq!(
        jcode_env::var("JCODE_RUNTIME_PROVIDER").ok().as_deref(),
        Some("claude-api")
    );

    for (key, value) in saved {
        if let Some(value) = value {
            crate::env::set_var(key, value);
        } else {
            crate::env::remove_var(key);
        }
    }
    crate::config::invalidate_config_cache();
    crate::auth::AuthStatus::invalidate_cache();
}

#[tokio::test(flavor = "multi_thread")]
#[allow(
    clippy::await_holding_lock,
    reason = "test env locks intentionally stay held across provider init to isolate process-global auth env"
)]
async fn explicit_openai_api_choice_overrides_configured_compatible_default() {
    let _guard = lock_env();
    let dir = TempDir::new().expect("temp dir");
    let keys = [
        "JCODE_HOME",
        "OPENAI_API_KEY",
        "JCODE_PROVIDER_PROFILE_ACTIVE",
        "JCODE_PROVIDER_PROFILE_NAME",
        "JCODE_NAMED_PROVIDER_PROFILE",
        "JCODE_RUNTIME_PROVIDER",
        "JCODE_ACTIVE_PROVIDER",
        "JCODE_INITIAL_PROVIDER_EXPLICIT",
    ];
    let saved: Vec<(&str, Option<String>)> = keys
        .iter()
        .map(|key| (*key, jcode_env::var(key).ok()))
        .collect();

    crate::env::set_var("JCODE_HOME", dir.path());
    crate::env::set_var("OPENAI_API_KEY", "sk-openai-api-test");
    for key in keys.iter().skip(2) {
        crate::env::remove_var(key);
    }
    std::fs::write(
        dir.path().join("config.toml"),
        r#"
[provider]
default_provider = "local-gateway"
default_model = "gateway-default"

[providers.local-gateway]
type = "openai-compatible"
base_url = "http://localhost:1234/v1"
auth = "none"
default_model = "gateway-default"
requires_api_key = false
"#,
    )
    .expect("write competing configured provider default");
    crate::config::invalidate_config_cache();
    crate::auth::AuthStatus::invalidate_cache();

    let provider = init_provider_for_validation(&ProviderChoice::OpenaiApi, Some("gpt-5.6-luna"))
        .await
        .expect("explicit OpenAI API provider should override configured defaults");

    assert_eq!(provider.active_auth_method_label(), Some("API key"));
    assert_eq!(provider.model(), "gpt-5.6-luna");
    assert_eq!(
        jcode_env::var("JCODE_RUNTIME_PROVIDER").ok().as_deref(),
        Some("openai-api")
    );

    for (key, value) in saved {
        if let Some(value) = value {
            crate::env::set_var(key, value);
        } else {
            crate::env::remove_var(key);
        }
    }
    crate::config::invalidate_config_cache();
    crate::auth::AuthStatus::invalidate_cache();
}

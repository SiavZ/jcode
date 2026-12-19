// Purpose: Validate configurable key locations and independent Anthropic API and OAuth assessments.
// Invariants: Reject unsafe override names and prevent either credential method from borrowing the other method’s availability.
// Outbound module/file tree:
// crates/jcode-base/src/auth/tests/login_sources.rs
// ├── crates/jcode-base/src/auth/status_assessment.rs
// ├── crates/jcode-base/src/auth/status_cache.rs
// ├── crates/jcode-base/src/auth/status_cache/invalidation.rs
// ├── crates/jcode-base/src/auth/status_types.rs
// ├── crates/jcode-base/src/auth/tests.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: std [test]
// └── external: tempfile [test]
use super::*;

#[test]
fn configured_api_key_source_uses_valid_overrides() {
    let _lock = crate::storage::lock_test_env();
    let key_var = "JCODE_OPENAI_COMPAT_API_KEY_NAME";
    let file_var = "JCODE_OPENAI_COMPAT_ENV_FILE";
    let prev_key = jcode_env::var(key_var).ok();
    let prev_file = jcode_env::var(file_var).ok();

    crate::env::set_var(key_var, "GROQ_API_KEY");
    crate::env::set_var(file_var, "groq.env");

    let source = crate::provider_catalog::configured_api_key_source(
        key_var,
        file_var,
        "OPENAI_COMPAT_API_KEY",
        "compat.env",
    );
    assert_eq!(
        source,
        Some(("GROQ_API_KEY".to_string(), "groq.env".to_string()))
    );

    if let Some(v) = prev_key {
        crate::env::set_var(key_var, v);
    } else {
        crate::env::remove_var(key_var);
    }
    if let Some(v) = prev_file {
        crate::env::set_var(file_var, v);
    } else {
        crate::env::remove_var(file_var);
    }
}

#[test]
fn configured_api_key_source_rejects_invalid_values() {
    let _lock = crate::storage::lock_test_env();
    let key_var = "JCODE_OPENAI_COMPAT_API_KEY_NAME";
    let file_var = "JCODE_OPENAI_COMPAT_ENV_FILE";
    let prev_key = jcode_env::var(key_var).ok();
    let prev_file = jcode_env::var(file_var).ok();

    crate::env::set_var(key_var, "bad-key");
    crate::env::set_var(file_var, "../bad.env");

    let source = crate::provider_catalog::configured_api_key_source(
        key_var,
        file_var,
        "OPENAI_COMPAT_API_KEY",
        "compat.env",
    );
    assert!(source.is_none());

    if let Some(v) = prev_key {
        crate::env::set_var(key_var, v);
    } else {
        crate::env::remove_var(key_var);
    }
    if let Some(v) = prev_file {
        crate::env::set_var(file_var, v);
    } else {
        crate::env::remove_var(file_var);
    }
}

#[test]
fn anthropic_api_provider_reports_api_key_independently_of_oauth() {
    // Regression: the `anthropic-api` (API-key) login provider used to share the
    // OAuth/subscription credential's availability via `auth_state_key::Anthropic`.
    // That made it claim "available / OAuth + API key" even with zero API key
    // configured, then fail at request time (API-key mode never falls back to
    // OAuth). It must report purely on the presence of an Anthropic API key.
    let _lock = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().expect("create temp dir");
    let home = temp.path().join("home");
    let xdg = temp.path().join("xdg");
    std::fs::create_dir_all(&home).expect("create temp home");
    std::fs::create_dir_all(&xdg).expect("create temp xdg config");
    let saved = ["JCODE_HOME", "XDG_CONFIG_HOME", "HOME", "ANTHROPIC_API_KEY"]
        .into_iter()
        .map(|key| (key, jcode_env::var_os(key)))
        .collect::<Vec<_>>();

    crate::env::set_var("JCODE_HOME", temp.path().join("jcode-home"));
    crate::env::set_var("XDG_CONFIG_HOME", &xdg);
    crate::env::set_var("HOME", &home);
    crate::env::remove_var("ANTHROPIC_API_KEY");
    AuthStatus::invalidate_cache();

    // No API key anywhere: the API-key provider must be NotConfigured, even if
    // OAuth credentials happen to exist for the separate `claude` provider.
    let status = AuthStatus::check_fast();
    let api = status.assessment_for_provider(crate::provider_catalog::ANTHROPIC_API_LOGIN_PROVIDER);
    assert_eq!(
        api.state,
        AuthState::NotConfigured,
        "anthropic-api must not borrow OAuth availability"
    );
    assert_eq!(api.method_detail, "not configured");

    // With an API key present (env here; config-file path is covered separately),
    // the API-key provider becomes available and names ANTHROPIC_API_KEY honestly.
    crate::env::set_var("ANTHROPIC_API_KEY", "sk-ant-api-test-key");
    AuthStatus::invalidate_cache();
    let status = AuthStatus::check_fast();
    let api = status.assessment_for_provider(crate::provider_catalog::ANTHROPIC_API_LOGIN_PROVIDER);
    assert_eq!(api.state, AuthState::Available);
    assert!(
        api.method_detail.contains("ANTHROPIC_API_KEY"),
        "method detail should name the API key env: {}",
        api.method_detail
    );

    for (key, value) in saved {
        restore_env_var(key, value);
    }
    AuthStatus::invalidate_cache();
}

#[test]
fn claude_oauth_provider_reports_oauth_independently_of_api_key() {
    // Mirror of the regression above: the `claude` (OAuth/subscription) login
    // provider must report on OAuth credentials alone. An ANTHROPIC_API_KEY
    // used to leak into `auth_state_key::Anthropic`, making the OAuth row claim
    // "available / OAuth + API key" with zero OAuth accounts -- contradicting
    // the separate `anthropic-api` row and the header's active-route tag.
    let _lock = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().expect("create temp dir");
    let home = temp.path().join("home");
    let xdg = temp.path().join("xdg");
    std::fs::create_dir_all(&home).expect("create temp home");
    std::fs::create_dir_all(&xdg).expect("create temp xdg config");
    let saved = ["JCODE_HOME", "XDG_CONFIG_HOME", "HOME", "ANTHROPIC_API_KEY"]
        .into_iter()
        .map(|key| (key, jcode_env::var_os(key)))
        .collect::<Vec<_>>();

    crate::env::set_var("JCODE_HOME", temp.path().join("jcode-home"));
    crate::env::set_var("XDG_CONFIG_HOME", &xdg);
    crate::env::set_var("HOME", &home);
    // API key present, no OAuth anywhere: the OAuth provider must stay
    // NotConfigured and must not describe the API key as its method.
    crate::env::set_var("ANTHROPIC_API_KEY", "sk-ant-api-test-key");
    AuthStatus::invalidate_cache();

    let status = AuthStatus::check_fast();
    let oauth = status.assessment_for_provider(crate::provider_catalog::CLAUDE_LOGIN_PROVIDER);
    assert_eq!(
        oauth.state,
        AuthState::NotConfigured,
        "claude (OAuth) must not borrow API-key availability"
    );
    assert_eq!(oauth.method_detail, "not configured");
    assert!(
        !oauth.credential_source_detail.contains("ANTHROPIC_API_KEY"),
        "OAuth row must not attribute the API key as its source: {}",
        oauth.credential_source_detail
    );

    // The API-key row still owns that credential.
    let api = status.assessment_for_provider(crate::provider_catalog::ANTHROPIC_API_LOGIN_PROVIDER);
    assert_eq!(api.state, AuthState::Available);

    for (key, value) in saved {
        restore_env_var(key, value);
    }
    AuthStatus::invalidate_cache();
}

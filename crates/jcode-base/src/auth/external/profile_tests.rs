// Purpose: Exercise Hermes credential pools and OpenClaw profile selection and flattening.
// Invariants: Retain legacy store precedence and recognize numeric and RFC3339 Hermes expiry values.
// Outbound module/file tree:
// crates/jcode-base/src/auth/external/profile_tests.rs
// ├── crates/jcode-base/src/auth/external.rs
// ├── crates/jcode-base/src/auth/external/sources.rs
// ├── crates/jcode-base/src/auth/external/trust.rs
// ├── crates/jcode-base/src/auth/external_tests.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: chrono [test]
// ├── external: serde_json [test]
// └── external: std [test]
use super::*;

#[test]
fn hermes_api_key_imports_from_credential_pool() {
    let _guard = crate::storage::lock_test_env();
    let dir = TempDir::new().unwrap();
    let prev = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", dir.path());

    let path = ExternalAuthSource::Hermes.path().unwrap();
    write_auth_file(
        &path,
        serde_json::json!({
            "version": 1,
            "active_provider": "anthropic",
            "credential_pool": {
                "anthropic": [
                    {
                        "id": "abc123",
                        "label": "manual",
                        "auth_type": "api_key",
                        "priority": 0,
                        "source": "manual:1",
                        "access_token": "sk-ant-hermes"
                    }
                ]
            }
        }),
    );

    assert!(load_api_key_for_env("ANTHROPIC_API_KEY").is_none());
    trust_external_auth_source(ExternalAuthSource::Hermes).unwrap();
    assert_eq!(
        load_api_key_for_env("ANTHROPIC_API_KEY").as_deref(),
        Some("sk-ant-hermes")
    );

    if let Some(prev) = prev {
        crate::env::set_var("JCODE_HOME", prev);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
}

#[test]
fn hermes_oauth_tokens_import_from_credential_pool() {
    let _guard = crate::storage::lock_test_env();
    let dir = TempDir::new().unwrap();
    let prev = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", dir.path());

    let path = ExternalAuthSource::Hermes.path().unwrap();
    write_auth_file(
        &path,
        serde_json::json!({
            "version": 1,
            "credential_pool": {
                "openai-codex": [
                    {
                        "id": "def456",
                        "label": "loopback_pkce",
                        "auth_type": "oauth_external",
                        "priority": 0,
                        "source": "loopback_pkce",
                        "access_token": "codex-access",
                        "refresh_token": "codex-refresh",
                        "expires_at_ms": chrono::Utc::now().timestamp_millis() + 60_000
                    }
                ]
            }
        }),
    );

    assert!(load_openai_oauth_tokens().is_none());
    trust_external_auth_source(ExternalAuthSource::Hermes).unwrap();
    let tokens = load_openai_oauth_tokens().expect("oauth tokens imported");
    assert_eq!(tokens.access_token, "codex-access");
    assert_eq!(tokens.refresh_token, "codex-refresh");

    if let Some(prev) = prev {
        crate::env::set_var("JCODE_HOME", prev);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
}

#[test]
fn hermes_oauth_tokens_parse_rfc3339_expiry() {
    let _guard = crate::storage::lock_test_env();
    let dir = TempDir::new().unwrap();
    let prev = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", dir.path());

    let future = chrono::Utc::now() + chrono::Duration::minutes(5);
    let path = ExternalAuthSource::Hermes.path().unwrap();
    write_auth_file(
        &path,
        serde_json::json!({
            "version": 1,
            "credential_pool": {
                "anthropic": [
                    {
                        "auth_type": "oauth_external",
                        "access_token": "claude-access",
                        "refresh_token": "claude-refresh",
                        "expires_at": future.to_rfc3339()
                    }
                ]
            }
        }),
    );

    trust_external_auth_source(ExternalAuthSource::Hermes).unwrap();
    let tokens = load_anthropic_oauth_tokens().expect("oauth tokens imported");
    assert_eq!(tokens.access_token, "claude-access");
    assert!(tokens.expires_at > chrono::Utc::now().timestamp_millis());

    if let Some(prev) = prev {
        crate::env::set_var("JCODE_HOME", prev);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
}

#[test]
fn openclaw_auth_profiles_store_resolves_and_flattens() {
    let _guard = crate::storage::lock_test_env();
    let dir = TempDir::new().unwrap();
    let prev = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", dir.path());

    // No legacy ~/.openclaw/agent/auth.json: the current per-agent
    // auth-profiles.json store must be discovered instead.
    let profiles_path =
        crate::storage::user_home_path(".openclaw/agents/main/agent/auth-profiles.json").unwrap();
    write_auth_file(
        &profiles_path,
        serde_json::json!({
            "version": 1,
            "profiles": {
                "openai:work": {
                    "type": "oauth",
                    "provider": "openai",
                    "access": "work-access",
                    "refresh": "work-refresh",
                    "expires": chrono::Utc::now().timestamp_millis() + 60_000
                },
                "openai:default": {
                    "type": "oauth",
                    "provider": "openai",
                    "access": "openclaw-access",
                    "refresh": "openclaw-refresh",
                    "expires": chrono::Utc::now().timestamp_millis() + 60_000
                },
                "openrouter:default": {
                    "type": "api_key",
                    "provider": "openrouter",
                    "key": "sk-or-openclaw"
                }
            }
        }),
    );

    assert_eq!(ExternalAuthSource::OpenClaw.path().unwrap(), profiles_path);
    trust_external_auth_source(ExternalAuthSource::OpenClaw).unwrap();

    // The `:default` profile wins over the sibling `openai:work` profile.
    let tokens = load_openai_oauth_tokens().expect("oauth tokens imported");
    assert_eq!(tokens.access_token, "openclaw-access");
    assert_eq!(
        load_api_key_for_env("OPENROUTER_API_KEY").as_deref(),
        Some("sk-or-openclaw")
    );

    if let Some(prev) = prev {
        crate::env::set_var("JCODE_HOME", prev);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
}

#[test]
fn openclaw_legacy_flat_auth_json_still_wins_when_present() {
    let _guard = crate::storage::lock_test_env();
    let dir = TempDir::new().unwrap();
    let prev = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", dir.path());

    // Both layouts exist: the original pi-fork path must take precedence so
    // previously-recorded trust decisions stay bound to the same file.
    let legacy_path = crate::storage::user_home_path(".openclaw/agent/auth.json").unwrap();
    write_auth_file(
        &legacy_path,
        serde_json::json!({
            "anthropic": { "type": "api_key", "key": "sk-ant-legacy" }
        }),
    );
    let profiles_path =
        crate::storage::user_home_path(".openclaw/agents/main/agent/auth-profiles.json").unwrap();
    write_auth_file(
        &profiles_path,
        serde_json::json!({ "version": 1, "profiles": {} }),
    );

    assert_eq!(ExternalAuthSource::OpenClaw.path().unwrap(), legacy_path);

    if let Some(prev) = prev {
        crate::env::set_var("JCODE_HOME", prev);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
}

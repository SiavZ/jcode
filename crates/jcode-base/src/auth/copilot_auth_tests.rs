// Purpose: Exercise enterprise routing, host normalization, cache scope, validation failure and exchange retry policy.
// Invariants: Tenant switches cannot reuse public credentials and only server failures qualify for retry.
// Outbound module/file tree:
// crates/jcode-base/src/auth/copilot_auth_tests.rs
// ├── crates/jcode-base/src/auth/copilot.rs
// ├── crates/jcode-base/src/auth/copilot/credentials.rs
// ├── crates/jcode-base/src/auth/copilot/selection.rs
// ├── crates/jcode-base/src/auth/copilot/token_files.rs
// ├── crates/jcode-base/src/auth/copilot_auth_tests/files.rs
// ├── crates/jcode-base/src/auth/copilot_auth_tests/models.rs
// ├── crates/jcode-base/src/auth/copilot_endpoints.rs
// ├── crates/jcode-base/src/auth/copilot_protocol.rs
// ├── crates/jcode-base/src/auth/validation.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [test]
// ├── external: chrono [test]
// ├── external: jcode_env [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tempfile [test]
use super::*;
use anyhow::{Result, anyhow};

use tempfile::TempDir;

const TEST_ENTERPRISE_HOST: &str = "example.ghe.com";

#[test]
fn should_preserve_response_only_model_endpoints_from_the_live_catalog() -> Result<()> {
    let model: CopilotModelInfo = serde_json::from_value(serde_json::json!({
        "id": "gpt-6.1-sol",
        "supported_endpoints": ["/responses", "ws:/responses"]
    }))?;

    assert_eq!(model.supported_endpoints, ["/responses", "ws:/responses"]);
    Ok(())
}

#[test]
fn should_choose_a_live_picker_model_when_legacy_models_are_unavailable() -> Result<()> {
    let model: CopilotModelInfo = serde_json::from_value(serde_json::json!({
        "id": "gpt-6.1-sol",
        "model_picker_enabled": true
    }))?;

    assert_eq!(
        choose_default_model(&[model]).as_deref(),
        Some("gpt-6.1-sol")
    );
    Ok(())
}

#[test]
fn should_preserve_public_endpoints_without_enterprise_configuration() -> Result<()> {
    let endpoints = CopilotEndpoints::from_enterprise_url(None)?;

    assert_eq!(
        endpoints,
        CopilotEndpoints {
            host: "github.com".to_string(),
            device_code_url: GITHUB_DEVICE_CODE_URL.to_string(),
            access_token_url: GITHUB_ACCESS_TOKEN_URL.to_string(),
            token_url: COPILOT_TOKEN_URL.to_string(),
            github_api_base: "https://api.github.com".to_string(),
            api_base: COPILOT_API_BASE.to_string(),
        }
    );
    Ok(())
}

#[test]
fn should_route_all_enterprise_endpoints_to_the_configured_tenant() -> Result<()> {
    let endpoints = CopilotEndpoints::from_enterprise_url(Some(TEST_ENTERPRISE_HOST))?;

    assert_eq!(
        endpoints,
        CopilotEndpoints {
            host: TEST_ENTERPRISE_HOST.to_string(),
            device_code_url: "https://example.ghe.com/login/device/code".to_string(),
            access_token_url: "https://example.ghe.com/login/oauth/access_token".to_string(),
            token_url: "https://api.example.ghe.com/copilot_internal/v2/token".to_string(),
            github_api_base: "https://api.example.ghe.com".to_string(),
            api_base: "https://copilot-api.example.ghe.com".to_string(),
        }
    );
    Ok(())
}

#[test]
fn should_normalize_https_enterprise_configuration() -> Result<()> {
    let endpoints = CopilotEndpoints::from_enterprise_url(Some("https://EXAMPLE.ghe.com/"))?;

    assert_eq!(endpoints.host, TEST_ENTERPRISE_HOST);
    Ok(())
}

#[test]
fn should_reject_an_enterprise_url_with_a_path() {
    assert!(CopilotEndpoints::from_enterprise_url(Some("example.ghe.com/api/v3")).is_err());
}

#[test]
fn should_reject_an_insecure_enterprise_url() {
    assert!(CopilotEndpoints::from_enterprise_url(Some("http://example.ghe.com")).is_err());
}

#[test]
fn should_reject_enterprise_url_credentials() {
    assert!(CopilotEndpoints::from_enterprise_url(Some("user@example.ghe.com")).is_err());
}

#[test]
fn should_reject_enterprise_url_whitespace() {
    assert!(CopilotEndpoints::from_enterprise_url(Some("example.ghe.com\n")).is_err());
}

#[test]
fn should_reject_enterprise_ip_addresses() {
    assert!(CopilotEndpoints::from_enterprise_url(Some("127.0.0.1")).is_err());
}

#[test]
fn should_select_only_the_configured_enterprise_host_token() -> Result<()> {
    let config = serde_json::from_value(serde_json::json!({
        "github.com": {"oauth_token": "gho_public"},
        "other.ghe.com": {"oauth_token": "gho_other"},
        "example.ghe.com": {"oauth_token": "gho_enterprise"}
    }))?;

    assert_eq!(
        select_preferred_token(&config, TEST_ENTERPRISE_HOST, false).map(String::as_str),
        Some("gho_enterprise")
    );
    Ok(())
}

#[test]
fn should_accept_enterprise_apps_json_client_id_suffix() -> Result<()> {
    let config = serde_json::from_value(serde_json::json!({
        "https://example.ghe.com:Iv1.b507a08c87ecfe98": {"oauth_token": "gho_enterprise"}
    }))?;

    assert_eq!(
        select_preferred_token(&config, TEST_ENTERPRISE_HOST, false).map(String::as_str),
        Some("gho_enterprise")
    );
    Ok(())
}

#[test]
fn should_not_reuse_public_credentials_for_enterprise() -> Result<()> {
    let config = serde_json::from_value(serde_json::json!({
        "github.com": {"oauth_token": "gho_public"}
    }))?;

    assert_eq!(
        select_preferred_token(&config, TEST_ENTERPRISE_HOST, false),
        None
    );
    Ok(())
}

#[test]
fn should_extract_the_matching_enterprise_cli_account() {
    let value = serde_json::json!({
        "logged_in_users": [
            {"github_host": "https://github.com", "token": "gho_public"},
            {"github_host": "https://example.ghe.com", "token": "gho_enterprise"}
        ]
    });

    assert_eq!(
        find_host_token(&value, TEST_ENTERPRISE_HOST),
        Some("gho_enterprise".to_string())
    );
}

#[test]
fn should_reject_unscoped_cli_tokens_for_enterprise() {
    let value = serde_json::json!({"auth": {"token": "gho_public"}});

    assert_eq!(find_host_token(&value, TEST_ENTERPRISE_HOST), None);
}

#[test]
fn should_not_reuse_cached_credentials_after_switching_hosts_or_scope() {
    let _guard = crate::storage::lock_test_env();
    let scope = CredentialCacheScope {
        paths: vec![],
        trusted: Default::default(),
        allow_gh_cli: false,
    };
    cache_github_token("github.com", &scope, "gho_public");

    assert_eq!(cached_github_token(TEST_ENTERPRISE_HOST, &scope), None);
    assert_eq!(
        cached_github_token("github.com", &scope).as_deref(),
        Some("gho_public")
    );
    let opted_in = CredentialCacheScope {
        allow_gh_cli: true,
        ..scope
    };
    assert_eq!(cached_github_token("github.com", &opted_in), None);
    invalidate_github_token_cache();
}

#[test]
fn should_save_enterprise_credentials_under_the_tenant_host() -> Result<()> {
    let _guard = crate::storage::lock_test_env();
    let _restore = EnvRestore::capture("JCODE_HOME");
    let dir = TempDir::new()?;
    crate::env::set_var("JCODE_HOME", dir.path());
    let mut config = crate::config::Config::default();
    config.provider.copilot_enterprise_url = Some(TEST_ENTERPRISE_HOST.to_string());
    config.save()?;

    save_github_token("gho_enterprise", "testuser")?;
    let saved: Value = serde_json::from_str(&std::fs::read_to_string(saved_hosts_path())?)?;

    assert_eq!(
        saved,
        serde_json::json!({
            "example.ghe.com": {
                "oauth_token": "gho_enterprise",
                "user": "testuser",
                "jcode_saved": true
            }
        })
    );
    invalidate_github_token_cache();
    Ok(())
}

struct EnvRestore {
    key: &'static str,
    previous: Option<std::ffi::OsString>,
}

impl EnvRestore {
    fn capture(key: &'static str) -> Self {
        Self {
            key,
            previous: jcode_env::var_os(key),
        }
    }
}

impl Drop for EnvRestore {
    fn drop(&mut self) {
        match &self.previous {
            Some(value) => crate::env::set_var(self.key, value),
            None => crate::env::remove_var(self.key),
        }
    }
}

#[test]
fn load_token_multiple_hosts() -> Result<()> {
    let dir = TempDir::new().map_err(|e| anyhow!(e))?;
    let path = dir.path().join("hosts.json");
    let data = serde_json::json!({
        "api.github.com": {
            "oauth_token": "gho_api",
            "user": "user1"
        },
        "github.com": {
            "oauth_token": "gho_primary",
            "user": "user2"
        },
        "https://github.com/extra/path": {
            "oauth_token": "gho_path",
            "user": "user3"
        }
    });
    std::fs::write(&path, serde_json::to_string(&data)?)?;

    let token = load_token_from_json(&path.to_path_buf())?;
    assert_eq!(token, "gho_primary");
    Ok(())
}

#[test]
fn normalize_github_host_key_accepts_common_forms() {
    assert_eq!(
        normalize_github_host_key("https://github.com/login"),
        Some("github.com".to_string())
    );
    assert_eq!(
        normalize_github_host_key("api.github.com"),
        Some("api.github.com".to_string())
    );
    assert_eq!(
        normalize_github_host_key("sub.github.com/path"),
        Some("sub.github.com".to_string())
    );
}

#[test]
fn normalize_github_host_key_rejects_non_github_hosts() {
    assert_eq!(normalize_github_host_key("gitlab.com"), None);
    assert_eq!(normalize_github_host_key(""), None);
}

/// Regression test for issue #641: GitHub's `apps.json` keys carry a client-id
/// suffix after a colon. Those entries hold valid tokens and must normalize,
/// otherwise the credential is silently dropped and jcode falls through to a
/// possibly stale token from a lower-priority source.
#[test]
fn normalize_github_host_key_accepts_apps_json_client_id_suffix() {
    assert_eq!(
        normalize_github_host_key("github.com:Iv1.b507a08c87ecfe98"),
        Some("github.com".to_string())
    );
    assert_eq!(
        normalize_github_host_key("api.github.com:Iv1.b507a08c87ecfe98"),
        Some("api.github.com".to_string())
    );
    // A colon suffix does not make a non-GitHub host acceptable.
    assert_eq!(normalize_github_host_key("gitlab.com:Iv1.abc"), None);
}

#[test]
fn live_verify_failure_record_blocks_auto_use() -> Result<()> {
    // Lock the test env and isolate JCODE_HOME so the validation record we write
    // does not touch the developer's real auth-validation.json.
    let _guard = crate::storage::lock_test_env();
    let dir = TempDir::new().map_err(|e| anyhow!(e))?;
    let prev_jcode_home = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", dir.path());

    // Ensure no env token is present, otherwise the gate short-circuits to
    // "allowed" regardless of the saved record.
    let prev_env: Vec<(&str, Option<std::ffi::OsString>)> =
        ["COPILOT_GITHUB_TOKEN", "GH_TOKEN", "GITHUB_TOKEN"]
            .into_iter()
            .map(|k| (k, jcode_env::var_os(k)))
            .collect();
    for (k, _) in &prev_env {
        crate::env::remove_var(k);
    }

    // A banned/ineligible account produces exactly this failure summary shape
    // from `exchange_github_token`; `verify_copilot_credentials_live` persists
    // it verbatim. The auto-use gate must treat it as blocking.
    let record = crate::auth::validation::ProviderValidationRecord {
        checked_at_ms: chrono::Utc::now().timestamp_millis(),
        success: false,
        provider_smoke_ok: Some(false),
        tool_smoke_ok: None,
        summary: "Copilot token exchange failed (HTTP 403): access blocked".to_string(),
    };
    crate::auth::validation::save("copilot", record)?;

    assert!(
        validation_failure_blocks_auto_use(),
        "a recent banned-account exchange failure must block auto-use"
    );

    // A successful exchange record must NOT block auto-use.
    let ok_record = crate::auth::validation::ProviderValidationRecord {
        checked_at_ms: chrono::Utc::now().timestamp_millis(),
        success: true,
        provider_smoke_ok: Some(true),
        tool_smoke_ok: None,
        summary: "copilot token exchange ok".to_string(),
    };
    crate::auth::validation::save("copilot", ok_record)?;
    assert!(
        !validation_failure_blocks_auto_use(),
        "a successful exchange must not block auto-use"
    );

    for (k, prev) in prev_env {
        if let Some(prev) = prev {
            crate::env::set_var(k, prev);
        }
    }
    if let Some(prev) = prev_jcode_home {
        crate::env::set_var("JCODE_HOME", prev);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
    Ok(())
}

#[test]
fn token_exchange_backoff_is_exponential_and_capped() {
    assert_eq!(super::token_exchange_backoff_ms(1), 500);
    assert_eq!(super::token_exchange_backoff_ms(2), 1_000);
    assert_eq!(super::token_exchange_backoff_ms(3), 2_000);
    assert_eq!(super::token_exchange_backoff_ms(4), 4_000);
    assert_eq!(super::token_exchange_backoff_ms(5), 4_000);
    assert_eq!(super::token_exchange_backoff_ms(100), 4_000);
}

#[test]
fn token_exchange_retries_only_5xx() {
    assert!(super::token_exchange_retryable_status(500));
    assert!(super::token_exchange_retryable_status(502));
    assert!(super::token_exchange_retryable_status(503));
    assert!(super::token_exchange_retryable_status(599));
    assert!(!super::token_exchange_retryable_status(400));
    assert!(!super::token_exchange_retryable_status(401));
    assert!(!super::token_exchange_retryable_status(403));
    assert!(!super::token_exchange_retryable_status(404));
    assert!(!super::token_exchange_retryable_status(429));
    assert!(!super::token_exchange_retryable_status(200));
}

#[path = "copilot_auth_tests/files.rs"]
mod files;
#[path = "copilot_auth_tests/models.rs"]
mod models;

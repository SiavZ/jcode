// Purpose: Exercise Copilot exchange failures, compatible provider separation, Azure validation and Cursor authentication.
// Invariants: Keep transport credentials distinct from provider readiness and respect the source available to each probe.
// Outbound module/file tree:
// crates/jcode-base/src/auth/tests/provider_status.rs
// ├── crates/jcode-base/src/auth/azure.rs
// ├── crates/jcode-base/src/auth/copilot.rs
// ├── crates/jcode-base/src/auth/status_assessment.rs
// ├── crates/jcode-base/src/auth/status_cache.rs
// ├── crates/jcode-base/src/auth/status_cache/invalidation.rs
// ├── crates/jcode-base/src/auth/status_probes.rs
// ├── crates/jcode-base/src/auth/status_types.rs
// ├── crates/jcode-base/src/auth/tests.rs
// ├── crates/jcode-base/src/auth/validation.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/provider/openrouter.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: chrono [test]
// ├── external: std [test]
// └── external: tempfile [test]
use super::*;

#[test]
fn copilot_recent_token_exchange_failure_is_not_auto_usable() {
    let _lock = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().expect("create temp dir");
    let prev_home = jcode_env::var_os("JCODE_HOME");
    let prev_copilot_token = jcode_env::var_os("COPILOT_GITHUB_TOKEN");
    let prev_gh_token = jcode_env::var_os("GH_TOKEN");
    let prev_github_token = jcode_env::var_os("GITHUB_TOKEN");

    crate::env::set_var("JCODE_HOME", temp.path());
    crate::env::remove_var("COPILOT_GITHUB_TOKEN");
    crate::env::remove_var("GH_TOKEN");
    crate::env::remove_var("GITHUB_TOKEN");
    AuthStatus::invalidate_cache();
    crate::auth::copilot::invalidate_github_token_cache();

    crate::auth::copilot::save_github_token("gho_saved_token", "tester")
        .expect("save copilot token");
    crate::auth::validation::save(
        "copilot",
        crate::auth::validation::ProviderValidationRecord {
            checked_at_ms: chrono::Utc::now().timestamp_millis(),
            success: false,
            provider_smoke_ok: None,
            tool_smoke_ok: None,
            summary:
                "refresh_probe: Copilot token exchange failed (HTTP 403 Forbidden): feature_flag_blocked"
                    .to_string(),
        },
    )
    .expect("save validation failure");

    AuthStatus::invalidate_cache();
    crate::auth::copilot::invalidate_github_token_cache();
    let status = AuthStatus::check_fast();
    assert_eq!(status.copilot, AuthState::Expired);
    assert!(!status.copilot_has_api_token);
    assert_eq!(
        copilot_auth_state_from_credentials(),
        (AuthState::Expired, false)
    );

    crate::env::set_var("GH_TOKEN", "gho_env_override");
    AuthStatus::invalidate_cache();
    crate::auth::copilot::invalidate_github_token_cache();
    let status = AuthStatus::check_fast();
    assert_eq!(status.copilot, AuthState::Available);
    assert!(status.copilot_has_api_token);

    restore_env_var("JCODE_HOME", prev_home);
    restore_env_var("COPILOT_GITHUB_TOKEN", prev_copilot_token);
    restore_env_var("GH_TOKEN", prev_gh_token);
    restore_env_var("GITHUB_TOKEN", prev_github_token);
    AuthStatus::invalidate_cache();
    crate::auth::copilot::invalidate_github_token_cache();
}

#[test]
fn openrouter_like_status_is_provider_specific() {
    let _lock = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().expect("create temp dir");
    // Issue #1479: a jcode-launched shell with an active named provider
    // profile exports these, and the named-profile check short-circuits the
    // per-provider key lookup. Clear them so the test sees only its own env.
    let keys = [
        "JCODE_HOME",
        "CHUTES_API_KEY",
        "OPENCODE_API_KEY",
        "JCODE_NAMED_PROVIDER_PROFILE",
        "JCODE_OPENROUTER_ALLOW_NO_AUTH",
        "JCODE_OPENROUTER_API_KEY_NAME",
        "JCODE_OPENROUTER_ENV_FILE",
        "JCODE_OPENROUTER_API_BASE",
    ];
    let saved = keys
        .into_iter()
        .map(|key| (key, jcode_env::var_os(key)))
        .collect::<Vec<_>>();
    for key in keys {
        crate::env::remove_var(key);
    }

    crate::env::set_var("JCODE_HOME", temp.path());
    crate::env::set_var("CHUTES_API_KEY", "chutes-test-key");
    AuthStatus::invalidate_cache();

    let status = AuthStatus::check_fast();
    let chutes_assessment =
        status.assessment_for_provider(crate::provider_catalog::CHUTES_LOGIN_PROVIDER);
    let opencode_assessment =
        status.assessment_for_provider(crate::provider_catalog::OPENCODE_LOGIN_PROVIDER);
    assert!(chutes_assessment.is_available());
    assert_eq!(opencode_assessment.state, AuthState::NotConfigured);
    assert_eq!(
        chutes_assessment.method_detail,
        "API key (`CHUTES_API_KEY`)".to_string()
    );

    for (key, value) in saved {
        restore_env_var(key, value);
    }
    AuthStatus::invalidate_cache();
}

#[test]
fn openrouter_status_excludes_shared_compatible_transport() {
    let _lock = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().expect("create temp dir");
    let keys = [
        "JCODE_HOME",
        "OPENAI_API_KEY",
        "OPENROUTER_API_KEY",
        "JCODE_OPENROUTER_API_BASE",
        "JCODE_OPENROUTER_API_KEY_NAME",
        "JCODE_OPENROUTER_ENV_FILE",
        "JCODE_OPENROUTER_PROVIDER_FEATURES",
        "JCODE_OPENROUTER_DYNAMIC_BEARER_PROVIDER",
        "JCODE_OPENROUTER_ALLOW_NO_AUTH",
        "JCODE_NAMED_PROVIDER_PROFILE",
        "JCODE_OPENROUTER_TRANSPORT_STATE",
    ];
    let saved = keys
        .into_iter()
        .map(|key| (key, jcode_env::var_os(key)))
        .collect::<Vec<_>>();

    for key in keys {
        crate::env::remove_var(key);
    }
    crate::env::set_var("JCODE_HOME", temp.path());

    crate::env::set_var("OPENAI_API_KEY", "openai-test-key");
    assert!(!crate::provider::openrouter::has_openrouter_credentials());
    AuthStatus::invalidate_cache();
    assert_eq!(
        AuthStatus::check_fast().openrouter,
        AuthState::NotConfigured
    );

    crate::env::set_var("JCODE_OPENROUTER_API_BASE", "https://example.test/v1");
    crate::env::set_var("JCODE_OPENROUTER_API_KEY_NAME", "OPENAI_API_KEY");
    assert!(crate::provider::openrouter::has_credentials());
    assert!(!crate::provider::openrouter::has_openrouter_credentials());

    crate::env::remove_var("JCODE_OPENROUTER_API_BASE");
    crate::env::remove_var("JCODE_OPENROUTER_API_KEY_NAME");
    crate::env::remove_var("OPENAI_API_KEY");
    crate::env::set_var("OPENROUTER_API_KEY", "openrouter-test-key");
    assert!(crate::provider::openrouter::has_openrouter_credentials());
    AuthStatus::invalidate_cache();
    assert_eq!(AuthStatus::check_fast().openrouter, AuthState::Available);

    for (key, value) in saved {
        restore_env_var(key, value);
    }
    AuthStatus::invalidate_cache();
}

#[test]
fn azure_readiness_distinguishes_credentials_from_deployment_validation() {
    let _lock = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().expect("create temp dir");
    let saved = [
        "JCODE_HOME",
        crate::auth::azure::ENDPOINT_ENV,
        crate::auth::azure::API_KEY_ENV,
        crate::auth::azure::MODEL_ENV,
        crate::auth::azure::USE_ENTRA_ENV,
    ]
    .into_iter()
    .map(|key| (key, jcode_env::var_os(key)))
    .collect::<Vec<_>>();

    crate::env::set_var("JCODE_HOME", temp.path());
    crate::env::set_var(
        crate::auth::azure::ENDPOINT_ENV,
        "https://example.openai.azure.com",
    );
    crate::env::set_var(crate::auth::azure::API_KEY_ENV, "azure-test-key");
    crate::env::set_var(crate::auth::azure::MODEL_ENV, "gpt-test-deployment");
    crate::env::remove_var(crate::auth::azure::USE_ENTRA_ENV);
    AuthStatus::invalidate_cache();

    let status = AuthStatus::check_fast();
    let assessment = status.assessment_for_provider(crate::provider_catalog::AZURE_LOGIN_PROVIDER);
    assert_eq!(assessment.state, AuthState::Available);
    assert_eq!(assessment.readiness, AuthReadinessLevel::CredentialPresent);
    assert!(
        assessment
            .health_summary()
            .contains("readiness: credential present")
    );

    crate::auth::validation::save(
        "azure",
        crate::auth::validation::ProviderValidationRecord {
            checked_at_ms: chrono::Utc::now().timestamp_millis(),
            success: false,
            provider_smoke_ok: Some(false),
            tool_smoke_ok: None,
            summary: "provider_smoke: deployment not found".to_string(),
        },
    )
    .expect("save failed validation");
    let assessment = status.assessment_for_provider(crate::provider_catalog::AZURE_LOGIN_PROVIDER);
    assert_eq!(assessment.readiness, AuthReadinessLevel::CredentialPresent);

    crate::auth::validation::save(
        "azure",
        crate::auth::validation::ProviderValidationRecord {
            checked_at_ms: chrono::Utc::now().timestamp_millis(),
            success: true,
            provider_smoke_ok: Some(true),
            tool_smoke_ok: None,
            summary: "provider_smoke: ok".to_string(),
        },
    )
    .expect("save successful validation");
    let assessment = status.assessment_for_provider(crate::provider_catalog::AZURE_LOGIN_PROVIDER);
    assert_eq!(assessment.readiness, AuthReadinessLevel::DeploymentValid);
    assert!(
        assessment
            .health_summary()
            .contains("readiness: deployment valid")
    );

    for (key, value) in saved {
        restore_env_var(key, value);
    }
    AuthStatus::invalidate_cache();
}

#[cfg(unix)]
#[test]
fn cursor_status_is_available_when_api_key_exists_without_cli() {
    let _lock = crate::storage::lock_test_env();
    let prev_access_token = jcode_env::var_os("CURSOR_ACCESS_TOKEN");
    let prev_refresh_token = jcode_env::var_os("CURSOR_REFRESH_TOKEN");
    let prev_api_key = jcode_env::var_os("CURSOR_API_KEY");
    let prev_cli_path = jcode_env::var_os("JCODE_CURSOR_CLI_PATH");
    let temp = tempfile::TempDir::new().expect("create temp dir");

    crate::env::remove_var("CURSOR_ACCESS_TOKEN");
    crate::env::remove_var("CURSOR_REFRESH_TOKEN");
    crate::env::set_var("CURSOR_API_KEY", "cursor-test-key");
    crate::env::set_var(
        "JCODE_CURSOR_CLI_PATH",
        temp.path().join("missing-cursor-agent"),
    );
    AuthStatus::invalidate_cache();

    let status = AuthStatus::check();
    assert_eq!(status.cursor, AuthState::Available);

    restore_env_var("CURSOR_ACCESS_TOKEN", prev_access_token);
    restore_env_var("CURSOR_REFRESH_TOKEN", prev_refresh_token);
    restore_env_var("CURSOR_API_KEY", prev_api_key);
    restore_env_var("JCODE_CURSOR_CLI_PATH", prev_cli_path);
    AuthStatus::invalidate_cache();
}

#[cfg(unix)]
#[test]
fn cursor_status_is_available_for_native_auth_without_cli() {
    let _lock = crate::storage::lock_test_env();
    let prev_access_token = jcode_env::var_os("CURSOR_ACCESS_TOKEN");
    let prev_refresh_token = jcode_env::var_os("CURSOR_REFRESH_TOKEN");
    let prev_api_key = jcode_env::var_os("CURSOR_API_KEY");
    let prev_cli_path = jcode_env::var_os("JCODE_CURSOR_CLI_PATH");
    let temp = tempfile::TempDir::new().expect("create temp dir");

    crate::env::set_var(
        "CURSOR_ACCESS_TOKEN",
        "eyJhbGciOiJub25lIn0.eyJleHAiIjo0MTAyNDQ0ODAwfQ.",
    );
    crate::env::remove_var("CURSOR_REFRESH_TOKEN");
    crate::env::remove_var("CURSOR_API_KEY");
    crate::env::set_var(
        "JCODE_CURSOR_CLI_PATH",
        temp.path().join("missing-cursor-agent"),
    );
    AuthStatus::invalidate_cache();

    let status = AuthStatus::check();
    assert_eq!(status.cursor, AuthState::Available);

    restore_env_var("CURSOR_ACCESS_TOKEN", prev_access_token);
    restore_env_var("CURSOR_REFRESH_TOKEN", prev_refresh_token);
    restore_env_var("CURSOR_API_KEY", prev_api_key);
    restore_env_var("JCODE_CURSOR_CLI_PATH", prev_cli_path);
    AuthStatus::invalidate_cache();
}

#[cfg(unix)]
#[test]
fn cursor_status_is_available_for_authenticated_cli_session() {
    let _lock = crate::storage::lock_test_env();
    let prev_api_key = jcode_env::var_os("CURSOR_API_KEY");
    let prev_cli_path = jcode_env::var_os("JCODE_CURSOR_CLI_PATH");
    let temp = tempfile::TempDir::new().expect("create temp dir");
    let mock_cli = write_mock_cursor_agent(
        temp.path(),
        "#!/bin/sh\nif [ \"$1\" = \"status\" ]; then\n  echo \"Authenticated\\nAccount: test@example.com\"\n  exit 0\nfi\nexit 1\n",
    );

    crate::env::remove_var("CURSOR_API_KEY");
    crate::env::set_var("JCODE_CURSOR_CLI_PATH", &mock_cli);
    AuthStatus::invalidate_cache();

    // Since 203c5cc95 jcode uses native Cursor auth only; a cursor-agent CLI
    // session alone must not report Cursor as available.
    let status = AuthStatus::check();
    assert_eq!(status.cursor, AuthState::NotConfigured);

    restore_env_var("CURSOR_API_KEY", prev_api_key);
    restore_env_var("JCODE_CURSOR_CLI_PATH", prev_cli_path);
    AuthStatus::invalidate_cache();
}

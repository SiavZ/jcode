// Purpose: Check full and fast probe parity, provider defaults, harness detection and token expiry boundaries.
// Invariants: Isolate environment changes and document the expected fast Cursor exception while keeping shared fields equal.
// Outbound module/file tree:
// crates/jcode-base/src/auth/tests.rs
// ├── crates/jcode-base/src/auth/azure.rs
// ├── crates/jcode-base/src/auth/commands.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/auth/provider_keys_1_tests.rs
// ├── crates/jcode-base/src/auth/status_cache.rs
// ├── crates/jcode-base/src/auth/status_cache/invalidation.rs
// ├── crates/jcode-base/src/auth/status_probes.rs
// ├── crates/jcode-base/src/auth/status_types.rs
// ├── crates/jcode-base/src/auth/test_harness.rs
// ├── crates/jcode-base/src/auth/tests/commands_and_cache.rs
// ├── crates/jcode-base/src/auth/tests/login_sources.rs
// ├── crates/jcode-base/src/auth/tests/provider_status.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/subscription_catalog.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: std [test]
// └── external: tempfile [test]
use super::*;
use std::ffi::OsString;

fn restore_env_var(key: &str, previous: Option<OsString>) {
    if let Some(previous) = previous {
        crate::env::set_var(key, previous);
    } else {
        crate::env::remove_var(key);
    }
}

#[cfg(unix)]
fn write_mock_cursor_agent(dir: &std::path::Path, script_body: &str) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;

    let path = dir.join("cursor-agent-mock");
    std::fs::write(&path, script_body).expect("write mock cursor agent");
    let mut permissions = std::fs::metadata(&path)
        .expect("stat mock cursor agent")
        .permissions();
    permissions.set_mode(0o700);
    std::fs::set_permissions(&path, permissions).expect("chmod mock cursor agent");
    path
}

#[test]
fn command_candidates_adds_extension_on_windows() {
    crate::env::set_var("PATHEXT", ".EXE;.BAT");
    let candidates = command_candidates("testcmd");
    if cfg!(windows) {
        let normalized: Vec<String> = candidates
            .iter()
            .map(|c| c.to_string_lossy().to_ascii_lowercase())
            .collect();
        assert!(normalized.iter().any(|c| c == "testcmd"));
        assert!(normalized.iter().any(|c| c == "testcmd.exe"));
        assert!(normalized.iter().any(|c| c == "testcmd.bat"));
    } else {
        assert_eq!(candidates.len(), 1);
        assert!(candidates.iter().any(|c| c == "testcmd"));
    }
}

#[test]
fn auth_state_default_is_not_configured() {
    let state = AuthState::default();
    assert_eq!(state, AuthState::NotConfigured);
}

#[test]
fn auth_status_default_all_not_configured() {
    let status = AuthStatus::default();
    assert_eq!(status.anthropic.state, AuthState::NotConfigured);
    assert_eq!(status.openrouter, AuthState::NotConfigured);
    assert_eq!(status.openai, AuthState::NotConfigured);
    assert_eq!(status.copilot, AuthState::NotConfigured);
    assert_eq!(status.cursor, AuthState::NotConfigured);
    assert_eq!(status.antigravity, AuthState::NotConfigured);
    assert!(!status.openai_has_oauth);
    assert!(!status.openai_has_api_key);
    assert!(!status.copilot_has_api_token);
    assert!(!status.anthropic.has_oauth);
    assert!(!status.anthropic.has_api_key);
}

#[test]
fn auth_status_check_fast_includes_bedrock_probe() {
    let _lock = crate::storage::lock_test_env();
    let prev_bedrock_enable = jcode_env::var_os("JCODE_BEDROCK_ENABLE");

    crate::env::set_var("JCODE_BEDROCK_ENABLE", "1");
    AuthStatus::invalidate_cache();

    let status = AuthStatus::check_fast();
    assert_eq!(status.bedrock, AuthState::Available);

    restore_env_var("JCODE_BEDROCK_ENABLE", prev_bedrock_enable);
    AuthStatus::invalidate_cache();
}

#[test]
fn full_and_fast_auth_status_match_for_shared_probe_fields() {
    let _lock = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().expect("create temp dir");
    let home = temp.path().join("home");
    let xdg = temp.path().join("xdg");
    std::fs::create_dir_all(&home).expect("create temp home");
    std::fs::create_dir_all(&xdg).expect("create temp xdg config");
    let saved = [
        "JCODE_HOME",
        "XDG_CONFIG_HOME",
        "HOME",
        crate::subscription_catalog::JCODE_API_KEY_ENV,
        "ANTHROPIC_API_KEY",
        "OPENAI_API_KEY",
        "OPENROUTER_API_KEY",
        "JCODE_OPENROUTER_API_BASE",
        "JCODE_OPENROUTER_API_KEY_NAME",
        "JCODE_OPENROUTER_ENV_FILE",
        "JCODE_OPENROUTER_CACHE_NAMESPACE",
        "JCODE_OPENROUTER_PROVIDER_FEATURES",
        "JCODE_OPENROUTER_TRANSPORT_STATE",
        "JCODE_OPENROUTER_ALLOW_NO_AUTH",
        "JCODE_OPENROUTER_MODEL_CATALOG",
        "JCODE_OPENROUTER_STATIC_MODELS",
        "JCODE_OPENROUTER_MODEL",
        "JCODE_OPENROUTER_DYNAMIC_BEARER_PROVIDER",
        crate::auth::azure::ENDPOINT_ENV,
        crate::auth::azure::API_KEY_ENV,
        crate::auth::azure::MODEL_ENV,
        crate::auth::azure::USE_ENTRA_ENV,
        "JCODE_BEDROCK_ENABLE",
        "COPILOT_GITHUB_TOKEN",
        "GH_TOKEN",
        "GITHUB_TOKEN",
        "CURSOR_API_KEY",
        "CURSOR_ACCESS_TOKEN",
        "CURSOR_REFRESH_TOKEN",
        "JCODE_CURSOR_CLI_PATH",
    ]
    .into_iter()
    .map(|key| (key, jcode_env::var_os(key)))
    .collect::<Vec<_>>();

    crate::env::set_var("JCODE_HOME", temp.path().join("jcode-home"));
    crate::env::set_var("XDG_CONFIG_HOME", &xdg);
    crate::env::set_var("HOME", &home);
    crate::env::set_var(
        crate::subscription_catalog::JCODE_API_KEY_ENV,
        "jcode-test-key",
    );
    crate::env::set_var("ANTHROPIC_API_KEY", "anthropic-test-key");
    crate::env::set_var("OPENAI_API_KEY", "openai-test-key");
    crate::env::set_var("OPENROUTER_API_KEY", "openrouter-test-key");
    for key in [
        "JCODE_OPENROUTER_API_BASE",
        "JCODE_OPENROUTER_API_KEY_NAME",
        "JCODE_OPENROUTER_ENV_FILE",
        "JCODE_OPENROUTER_CACHE_NAMESPACE",
        "JCODE_OPENROUTER_PROVIDER_FEATURES",
        "JCODE_OPENROUTER_TRANSPORT_STATE",
        "JCODE_OPENROUTER_ALLOW_NO_AUTH",
        "JCODE_OPENROUTER_MODEL_CATALOG",
        "JCODE_OPENROUTER_STATIC_MODELS",
        "JCODE_OPENROUTER_MODEL",
        "JCODE_OPENROUTER_DYNAMIC_BEARER_PROVIDER",
    ] {
        crate::env::remove_var(key);
    }
    crate::env::set_var(
        crate::auth::azure::ENDPOINT_ENV,
        "https://example.openai.azure.com",
    );
    crate::env::set_var(crate::auth::azure::API_KEY_ENV, "azure-test-key");
    crate::env::set_var(crate::auth::azure::MODEL_ENV, "gpt-test-deployment");
    crate::env::remove_var(crate::auth::azure::USE_ENTRA_ENV);
    crate::env::set_var("JCODE_BEDROCK_ENABLE", "1");
    crate::env::set_var("COPILOT_GITHUB_TOKEN", "gho_test_token");
    crate::env::remove_var("GH_TOKEN");
    crate::env::remove_var("GITHUB_TOKEN");
    crate::env::set_var("CURSOR_API_KEY", "cursor-test-key");
    crate::env::remove_var("CURSOR_ACCESS_TOKEN");
    crate::env::remove_var("CURSOR_REFRESH_TOKEN");
    crate::env::set_var(
        "JCODE_CURSOR_CLI_PATH",
        temp.path().join("missing-cursor-agent"),
    );
    AuthStatus::invalidate_cache();

    let (full, _) = build_auth_status_uncached(AuthProbeMode::Full);
    let (fast, _) = build_auth_status_uncached(AuthProbeMode::Fast);

    assert_auth_status_shared_fields_match(&full, &fast);
    assert_eq!(full.jcode, AuthState::Available);
    assert_eq!(full.anthropic.state, AuthState::Available);
    assert_eq!(full.openai, AuthState::Available);
    assert_eq!(full.openrouter, AuthState::Available);
    assert_eq!(full.azure, AuthState::Available);
    assert_eq!(full.bedrock, AuthState::Available);
    assert_eq!(full.copilot, AuthState::Available);
    assert_eq!(full.cursor, AuthState::Available);

    for (key, value) in saved {
        restore_env_var(key, value);
    }
    AuthStatus::invalidate_cache();
}

#[cfg(unix)]
#[test]
fn full_and_fast_auth_status_document_cursor_cli_exception() {
    let _lock = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().expect("create temp dir");
    let home = temp.path().join("home");
    let xdg = temp.path().join("xdg");
    std::fs::create_dir_all(&home).expect("create temp home");
    std::fs::create_dir_all(&xdg).expect("create temp xdg config");
    let saved = [
        "JCODE_HOME",
        "XDG_CONFIG_HOME",
        "HOME",
        "CURSOR_API_KEY",
        "CURSOR_ACCESS_TOKEN",
        "CURSOR_REFRESH_TOKEN",
        "JCODE_CURSOR_CLI_PATH",
    ]
    .into_iter()
    .map(|key| (key, jcode_env::var_os(key)))
    .collect::<Vec<_>>();
    let mock_cli = write_mock_cursor_agent(
        temp.path(),
        "#!/bin/sh\nif [ \"$1\" = \"status\" ]; then\n  echo \"Authenticated\\nAccount: test@example.com\"\n  exit 0\nfi\nexit 1\n",
    );

    crate::env::set_var("JCODE_HOME", temp.path().join("jcode-home"));
    crate::env::set_var("XDG_CONFIG_HOME", &xdg);
    crate::env::set_var("HOME", &home);
    crate::env::remove_var("CURSOR_API_KEY");
    crate::env::remove_var("CURSOR_ACCESS_TOKEN");
    crate::env::remove_var("CURSOR_REFRESH_TOKEN");
    crate::env::set_var("JCODE_CURSOR_CLI_PATH", &mock_cli);
    AuthStatus::invalidate_cache();

    let (full, _) = build_auth_status_uncached(AuthProbeMode::Full);
    let (fast, _) = build_auth_status_uncached(AuthProbeMode::Fast);

    // Since 203c5cc95 (native Cursor auth), neither full nor fast auth treats an
    // authenticated cursor-agent CLI session as usable credentials.
    assert_eq!(full.cursor, AuthState::NotConfigured);
    assert_eq!(fast.cursor, AuthState::NotConfigured);
    assert_eq!(
        full.cursor, fast.cursor,
        "cursor-agent CLI sessions are no longer probed by full or fast auth"
    );

    for (key, value) in saved {
        restore_env_var(key, value);
    }
    AuthStatus::invalidate_cache();
}

fn assert_auth_status_shared_fields_match(full: &AuthStatus, fast: &AuthStatus) {
    assert_eq!(full.jcode, fast.jcode, "jcode");
    assert_eq!(
        full.anthropic.state, fast.anthropic.state,
        "anthropic.state"
    );
    assert_eq!(
        full.anthropic.has_oauth, fast.anthropic.has_oauth,
        "anthropic.has_oauth"
    );
    assert_eq!(
        full.anthropic.has_api_key, fast.anthropic.has_api_key,
        "anthropic.has_api_key"
    );
    assert_eq!(full.openrouter, fast.openrouter, "openrouter");
    assert_eq!(full.azure, fast.azure, "azure");
    assert_eq!(
        full.azure_has_api_key, fast.azure_has_api_key,
        "azure api key"
    );
    assert_eq!(full.azure_uses_entra, fast.azure_uses_entra, "azure entra");
    assert_eq!(full.bedrock, fast.bedrock, "bedrock");
    assert_eq!(full.openai, fast.openai, "openai");
    assert_eq!(full.openai_has_oauth, fast.openai_has_oauth, "openai oauth");
    assert_eq!(
        full.openai_has_api_key, fast.openai_has_api_key,
        "openai api key"
    );
    assert_eq!(full.copilot, fast.copilot, "copilot");
    assert_eq!(
        full.copilot_has_api_token, fast.copilot_has_api_token,
        "copilot api token"
    );
    assert_eq!(full.antigravity, fast.antigravity, "antigravity");
    assert_eq!(full.gemini, fast.gemini, "gemini");
    assert_eq!(full.cursor, fast.cursor, "cursor");
    assert_eq!(full.google, fast.google, "google");
    assert_eq!(full.google_can_send, fast.google_can_send, "google send");
}

#[test]
fn provider_auth_default() {
    let auth = ProviderAuth::default();
    assert_eq!(auth.state, AuthState::NotConfigured);
    assert!(!auth.has_oauth);
    assert!(!auth.has_api_key);
}

#[test]
fn provider_auth_assessment_predicates_reflect_state() {
    fn assessment_with_state(state: AuthState) -> ProviderAuthAssessment {
        ProviderAuthAssessment {
            state,
            readiness: AuthReadinessLevel::None,
            method_detail: "test".to_string(),
            credential_source: AuthCredentialSource::None,
            credential_source_detail: "not configured".to_string(),
            expiry_confidence: AuthExpiryConfidence::Unknown,
            refresh_support: AuthRefreshSupport::Unknown,
            validation_method: AuthValidationMethod::Unknown,
            last_validation: None,
            last_refresh: None,
        }
    }

    let not_configured = assessment_with_state(AuthState::NotConfigured);
    assert!(!not_configured.is_configured());
    assert!(!not_configured.is_available());

    let expired = assessment_with_state(AuthState::Expired);
    assert!(expired.is_configured());
    assert!(!expired.is_available());

    let available = assessment_with_state(AuthState::Available);
    assert!(available.is_configured());
    assert!(available.is_available());
}

mod commands_and_cache;
mod login_sources;
mod provider_status;

/// Test binaries must never open real browser windows: login/onboarding flows
/// are exercised heavily by unit tests, and each ungated `open::that` pops an
/// OAuth page on the developer's desktop. `running_in_test_harness` detects
/// the Cargo `deps/` test-binary path, and `browser_suppressed` must honor
/// it even without --no-browser or NO_BROWSER/JCODE_NO_BROWSER.
#[test]
fn browser_suppressed_inside_test_harness_without_env_overrides() {
    assert!(
        super::running_in_test_harness(),
        "test binary should be detected even with a custom Cargo target directory"
    );
    assert!(
        super::browser_suppressed(false),
        "browser opens must be suppressed in test binaries even without --no-browser/env vars"
    );
}

#[test]
fn test_harness_paths_include_custom_cargo_target_directories() {
    for path in [
        "/work/target/debug/deps/test_binary-0123456789abcdef",
        "/work/target/debug/deps/custom_runner",
        "/build-cache/debug/deps/test_binary-0123456789abcdef",
        "/build-cache/aarch64-apple-darwin/release/deps/test_binary-0123456789abcdef",
        r"C:\build-cache\debug\deps\test_binary-0123456789abcdef.exe",
    ] {
        assert!(
            super::is_test_harness_path(path),
            "missed test binary: {path}"
        );
    }
    for path in [
        "/usr/local/bin/jcode",
        "/work/target/debug/jcode",
        "/build-cache/debug/deps/jcode",
        "/build-cache/debug/deps/libjcode-0123456789abcdef.rlib",
        "/build-cache/debug/deps/test_binary-not_a_cargo_hash",
    ] {
        assert!(
            !super::is_test_harness_path(path),
            "not a test binary: {path}"
        );
    }
}

/// Antigravity/Gemini access tokens live about an hour and are refreshed
/// transparently on the next request. Reporting `Expired` just because the
/// cached access token aged out made a fully working provider render as broken
/// in `/login`, the header, onboarding, and `jcode auth status`, which is what
/// the "antigravity is not working" reports actually were. Only a missing or
/// permanently rejected refresh token means the user must log in again.
#[test]
fn refreshable_token_state_covers_the_full_expiry_state_space() {
    let never_rejected = |_: &str| false;
    let always_rejected = |_: &str| true;

    // (case, expired access token, refresh token, refresh token rejected) -> state
    let cases: [(&str, bool, &str, bool, AuthState); 6] = [
        (
            "hourly access token expired but refresh works",
            true,
            "1//live-refresh-token",
            false,
            AuthState::Available,
        ),
        (
            "fresh access token",
            false,
            "1//live-refresh-token",
            false,
            AuthState::Available,
        ),
        (
            "fresh access token, no refresh token",
            false,
            "",
            false,
            AuthState::Available,
        ),
        (
            "expired with no refresh token needs re-login",
            true,
            "   ",
            false,
            AuthState::Expired,
        ),
        (
            "expired with revoked refresh token needs re-login",
            true,
            "1//revoked",
            true,
            AuthState::Expired,
        ),
        (
            "fresh access token is trusted even if an old refresh token was rejected",
            false,
            "1//revoked",
            true,
            AuthState::Available,
        ),
    ];

    for (case, expired, refresh_token, rejected, expected) in cases {
        let observed = if rejected {
            super::refreshable_token_state_with(
                Ok((expired, refresh_token.to_string())),
                always_rejected,
            )
        } else {
            super::refreshable_token_state_with(
                Ok((expired, refresh_token.to_string())),
                never_rejected,
            )
        };
        assert_eq!(observed, expected, "{case}");
    }
}

#[path = "provider_keys_1_tests.rs"]
mod provider_keys_1;

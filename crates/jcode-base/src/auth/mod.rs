// Purpose: Expose provider authentication, status and account APIs and decide whether login may launch a browser.
// Invariants: Explicit suppression and test isolation take precedence over cached environment probes. Only definite device or noninteractive choices suppress a browser automatically.
// Outbound module/file tree:
// crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/auth/account_control.rs
// ├── crates/jcode-base/src/auth/account_pin_tests.rs
// ├── crates/jcode-base/src/auth/account_pins.rs
// ├── crates/jcode-base/src/auth/account_pool.rs
// ├── crates/jcode-base/src/auth/account_selectors.rs
// ├── crates/jcode-base/src/auth/account_store.rs
// ├── crates/jcode-base/src/auth/active_method.rs
// ├── crates/jcode-base/src/auth/antigravity.rs
// ├── crates/jcode-base/src/auth/api_key_login.rs
// ├── crates/jcode-base/src/auth/azure.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/claude_cli_completion.rs
// ├── crates/jcode-base/src/auth/claude_code.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/commands.rs
// ├── crates/jcode-base/src/auth/copilot.rs
// ├── crates/jcode-base/src/auth/credential_signal.rs
// ├── crates/jcode-base/src/auth/credential_sources.rs
// ├── crates/jcode-base/src/auth/cursor.rs
// ├── crates/jcode-base/src/auth/doctor.rs
// ├── crates/jcode-base/src/auth/env_facts.rs
// ├── crates/jcode-base/src/auth/external.rs
// ├── crates/jcode-base/src/auth/gemini.rs
// ├── crates/jcode-base/src/auth/google.rs
// ├── crates/jcode-base/src/auth/google_oauth.rs
// ├── crates/jcode-base/src/auth/grok_build.rs
// ├── crates/jcode-base/src/auth/integration.rs
// ├── crates/jcode-base/src/auth/lifecycle.rs
// ├── crates/jcode-base/src/auth/login_diagnostics.rs
// ├── crates/jcode-base/src/auth/login_ui.rs
// ├── crates/jcode-base/src/auth/muse.rs
// ├── crates/jcode-base/src/auth/oauth.rs
// ├── crates/jcode-base/src/auth/refresh_coordinator.rs
// ├── crates/jcode-base/src/auth/refresh_state.rs
// ├── crates/jcode-base/src/auth/router_transfer.rs
// ├── crates/jcode-base/src/auth/status_assessment.rs
// ├── crates/jcode-base/src/auth/status_cache.rs
// ├── crates/jcode-base/src/auth/status_cache/generation.rs
// ├── crates/jcode-base/src/auth/status_cache/invalidation.rs
// ├── crates/jcode-base/src/auth/status_detail.rs
// ├── crates/jcode-base/src/auth/status_lookup.rs
// ├── crates/jcode-base/src/auth/status_probes.rs
// ├── crates/jcode-base/src/auth/status_types.rs
// ├── crates/jcode-base/src/auth/test_harness.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/auth/tests.rs
// ├── crates/jcode-base/src/auth/transfer.rs
// ├── crates/jcode-base/src/auth/validation.rs
// ├── external: jcode_env [runtime]
// ├── external: jcode_provider_core [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests.rs
// ├── crates/jcode-app-core/src/server/debug_model_choice/tests.rs
// ├── crates/jcode-app-core/src/server/provider_control/auth_change.rs
// ├── crates/jcode-base/src/auth/account_control.rs
// ├── crates/jcode-base/src/auth/account_pin_tests.rs
// ├── crates/jcode-base/src/auth/account_pins.rs
// ├── crates/jcode-base/src/auth/account_pool_rename_tests.rs
// ├── crates/jcode-base/src/auth/account_store/tests.rs
// ├── crates/jcode-base/src/auth/antigravity/login.rs
// ├── crates/jcode-base/src/auth/gemini/login.rs
// ├── crates/jcode-base/src/auth/google/login.rs
// ├── crates/jcode-base/src/auth/oauth/claude_login.rs
// ├── crates/jcode-base/src/auth/oauth/openai_login_helpers.rs
// ├── crates/jcode-base/src/auth/oauth_source_refresh.rs
// ├── crates/jcode-base/src/auth/status_assessment.rs
// ├── crates/jcode-base/src/auth/status_cache.rs
// ├── crates/jcode-base/src/auth/tests.rs
// ├── crates/jcode-base/src/browser_gx_tests.rs
// ├── crates/jcode-base/src/companion_client.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-base/src/memory/extraction_tests.rs
// ├── crates/jcode-base/src/provider/auth_change.rs
// ├── crates/jcode-base/src/provider/catalog_remote_routes.rs
// ├── crates/jcode-base/src/provider/catalog_routes.rs
// ├── crates/jcode-base/src/provider/catalog_routes/full.rs
// ├── crates/jcode-base/src/provider/catalog_routes/native.rs
// ├── crates/jcode-base/src/provider/catalog_routes/picker.rs
// ├── crates/jcode-base/src/provider/catalog_routes_tests.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/model_picker_routes.rs
// ├── crates/jcode-base/src/provider/models.rs
// ├── crates/jcode-base/src/provider/multi_provider/pool.rs
// ├── crates/jcode-base/src/provider/routing.rs
// ├── crates/jcode-base/src/provider/startup/bootstrap.rs
// ├── crates/jcode-base/src/provider/startup_account_pins.rs
// ├── crates/jcode-base/src/provider/state.rs
// ├── crates/jcode-base/src/provider/tests/anthropic_scopes.rs
// ├── crates/jcode-base/src/provider/tests/auth_refresh.rs
// ├── crates/jcode-base/src/provider/tests/catalog_memo.rs
// ├── crates/jcode-base/src/provider/tests/external_auth_refresh.rs
// ├── crates/jcode-base/src/provider/tests/model_resolution.rs
// ├── crates/jcode-base/src/provider/tests/openai_credentials.rs
// ├── crates/jcode-base/src/provider_catalog_muse_tests.rs
// ├── crates/jcode-base/src/sidecar/client.rs
// ├── crates/jcode-base/src/sidecar/response_helpers.rs
// ├── crates/jcode-base/src/sidecar/transport.rs
// ├── crates/jcode-base/src/terminal_launch.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-base/tests/header_cost_probe.rs
// ├── crates/jcode-provider-copilot-runtime/src/enterprise_tests.rs
// ├── crates/jcode-provider-doctor/src/lifecycle_driver.rs
// ├── crates/jcode-provider-doctor/src/lifecycle_driver/tests/cerebras.rs
// ├── crates/jcode-provider-openai-runtime/src/account_binding.rs
// ├── crates/jcode-provider-openai-runtime/src/account_binding_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_credentials.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/account_refresh.rs
// ├── crates/jcode-provider-openrouter-runtime/src/muse_native_tests.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_management/actions.rs
// ├── crates/jcode-tui/src/tui/app/helpers.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/openers.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_model_options.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_model_options_tests.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/errors.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/accounts_overlay_regressions.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/accounts_persistent_workflow.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/remote_account_switch_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/usage_details.rs
// ├── crates/jcode-tui/src/tui/app/tests/local_account_route_pins.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_sim.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/login_and_usage.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/token_cost.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_failover_routes_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/picker_route_priority.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/provider_route_picker_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/subscription_routes.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_02/model_completion.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/out_of_credit_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01/test_environment.rs
// ├── crates/jcode-tui/src/tui/login_picker.rs
// ├── crates/jcode-tui/src/tui/login_picker/tests.rs
// ├── crates/jcode-tui/src/tui/panel_state.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// └── src/cli/dispatch/server_lifecycle.rs
pub mod account_control;
pub mod account_pins;
pub mod account_pool;
pub mod account_selectors;
pub mod account_store;
pub mod active_method;
pub mod antigravity;
pub mod api_key_login;
pub mod azure;
pub mod claude;
pub mod claude_cli_completion;
pub mod claude_code;
pub mod codex;
mod commands;
pub mod copilot;
pub mod credential_signal;
pub mod cursor;
pub mod doctor;
pub mod env_facts;
pub mod external;
pub mod gemini;
pub mod google;
pub(crate) mod google_oauth;
pub mod grok_build;
pub mod integration;
pub mod lifecycle;
pub mod login_diagnostics;
pub mod login_ui;
pub mod muse;
pub mod oauth;
pub(crate) mod refresh_coordinator;
pub mod refresh_state;
pub mod router_transfer;
mod status_assessment;
mod status_cache;
mod status_detail;
mod status_lookup;
mod status_probes;
mod status_types;
#[cfg(any(test, feature = "test-support"))]
pub mod test_sandbox;
pub mod transfer;
pub mod validation;

pub(crate) use commands::command_exists;
#[cfg(test)]
pub(crate) use commands::{
    command_candidates, contains_path_separator, dedup_preserve_order, has_extension,
    is_wsl2_windows_path,
};

pub use status_cache::generation::{auth_status_generation, bump_auth_status_generation_for_tests};
#[cfg(test)]
use status_cache::invalidation::{AUTH_STATUS_CACHE, AUTH_STATUS_FAST_CACHE};
#[cfg(test)]
use status_cache::{AUTH_STATUS_CACHE_TTL_SECS, auth_cache_home_key};

#[cfg(test)]
use status_probes::{
    AuthProbeMode, apply_hidden_providers, build_auth_status_uncached,
    copilot_auth_state_from_credentials, refreshable_token_state_with,
};
pub use status_types::{
    AuthCredentialSource, AuthExpiryConfidence, AuthReadinessLevel, AuthRefreshSupport, AuthState,
    AuthStatus, AuthValidationMethod, ProviderAuth, ProviderAuthAssessment,
};

pub use active_method::{ActiveCredential, ResolvedProviderAuth, resolve_dual_credential_auth};
pub use jcode_provider_core::{AccountPin, AccountProviderKind, AccountScope};

pub fn browser_suppressed(cli_no_browser: bool) -> bool {
    cli_no_browser
        || env_truthy("NO_BROWSER")
        || env_truthy("JCODE_NO_BROWSER")
        || running_in_test_harness()
        || browser_unusable_here()
}

/// True when the probed environment says a browser launch cannot work.
///
/// Without this, jcode would open a browser that does not exist (or that opens
/// on the wrong machine, over SSH) and then wait out a callback timeout before
/// telling the user anything. Probing first turns a 60-second dead end into an
/// immediate fallback to a paste/device flow.
///
/// Deliberately conservative: only a *positive* determination suppresses the
/// browser, so an inconclusive probe never downgrades a working setup.
fn browser_unusable_here() -> bool {
    use crate::auth::env_facts::{AuthMethodChoice, EnvFacts};
    static CHOICE: std::sync::OnceLock<AuthMethodChoice> = std::sync::OnceLock::new();
    matches!(
        CHOICE.get_or_init(|| EnvFacts::probe().preferred_auth_method()),
        AuthMethodChoice::DeviceCode | AuthMethodChoice::ApiKeyNonInteractive
    )
}

/// True when the current process is a Rust test binary (`cargo test` /
/// `cargo nextest`). Cargo places hashed test executables in `deps/` beneath
/// its build directory, which can be relocated with `CARGO_TARGET_DIR`.
///
/// Used to keep tests from opening real browser windows (OAuth login pages,
/// files) on the developer's desktop: many login/onboarding flows are
/// exercised by TUI tests, and without this guard each test run could pop
/// multiple browser tabs. Set `JCODE_ALLOW_BROWSER_IN_TESTS=1` to opt out
/// (e.g. for an intentionally interactive live test).
pub fn running_in_test_harness() -> bool {
    static IN_TEST_HARNESS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *IN_TEST_HARNESS.get_or_init(|| {
        if env_truthy("JCODE_ALLOW_BROWSER_IN_TESTS") {
            return false;
        }
        // Hosted runners can relocate test binaries outside Cargo's deps directory.
        if cfg!(test) {
            return true;
        }
        std::env::current_exe()
            .ok()
            .map(|exe| is_test_harness_path(&exe.to_string_lossy()))
            .unwrap_or(false)
    })
}

mod test_harness;
use test_harness::is_test_harness_path;

fn env_truthy(key: &str) -> bool {
    jcode_env::var(key)
        .ok()
        .map(|value| {
            let trimmed = value.trim();
            !trimmed.is_empty() && trimmed != "0" && !trimmed.eq_ignore_ascii_case("false")
        })
        .unwrap_or(false)
}

fn summarize_sources(
    sources: Vec<Option<(AuthCredentialSource, String)>>,
) -> (AuthCredentialSource, String) {
    let mut collected = Vec::new();
    for source in sources.into_iter().flatten() {
        if !collected.iter().any(|(_, detail)| detail == &source.1) {
            collected.push(source);
        }
    }
    match collected.len() {
        0 => (AuthCredentialSource::None, "not configured".to_string()),
        1 => {
            let mut iter = collected.into_iter();
            if let Some(only) = iter.next() {
                only
            } else {
                unreachable!("collected.len() == 1 but no source was present")
            }
        }
        _ => (
            AuthCredentialSource::Mixed,
            collected
                .into_iter()
                .map(|(_, detail)| detail)
                .collect::<Vec<_>>()
                .join(" + "),
        ),
    }
}

#[path = "credential_sources.rs"]
mod credential_sources;
#[cfg(test)]
mod hidden_provider_tests {
    use super::*;

    #[test]
    fn hidden_providers_are_reported_not_configured() {
        let mut status = AuthStatus {
            cursor: AuthState::Available,
            copilot: AuthState::Available,
            copilot_has_api_token: true,
            gemini: AuthState::Available,
            ..Default::default()
        };
        apply_hidden_providers(&mut status, &[" Cursor ".into(), "copilot".into()]);
        assert_eq!(status.cursor, AuthState::NotConfigured);
        assert_eq!(status.copilot, AuthState::NotConfigured);
        assert!(!status.copilot_has_api_token);
        assert_eq!(status.gemini, AuthState::Available);
    }

    #[test]
    fn hiding_gemini_clears_the_selected_credential() {
        let mut status = AuthStatus {
            gemini: AuthState::Available,
            gemini_credential: Some(jcode_provider_core::ResolvedCredential::ApiKey),
            ..Default::default()
        };
        apply_hidden_providers(&mut status, &["gemini".into()]);
        assert_eq!(status.gemini, AuthState::NotConfigured);
        assert!(status.gemini_credential.is_none());
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "account_pin_tests.rs"]
mod account_pin_tests;

// Purpose: Expose authentication modules and status APIs, select browser behavior and resolve login targets to provider states.
// Invariants: OAuth and API key login targets report their own availability. Browser suppression honors explicit settings, test isolation and environment probes.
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
// ├── crates/jcode-base/src/auth/status_detail.rs
// ├── crates/jcode-base/src/auth/status_probes.rs
// ├── crates/jcode-base/src/auth/status_types.rs
// ├── crates/jcode-base/src/auth/test_harness.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/auth/tests.rs
// ├── crates/jcode-base/src/auth/transfer.rs
// ├── crates/jcode-base/src/auth/validation.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/bedrock.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/subscription_catalog.rs
// ├── external: jcode_env [runtime]
// ├── external: jcode_provider_core [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests.rs
// ├── crates/jcode-base/src/auth/account_control.rs
// ├── crates/jcode-base/src/auth/status_assessment.rs
// ├── crates/jcode-base/src/auth/status_cache.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-base/src/provider/catalog_remote_routes.rs
// ├── crates/jcode-base/src/provider/model_picker_routes.rs
// ├── crates/jcode-base/src/provider/routing.rs
// ├── crates/jcode-base/src/provider/startup_account_pins.rs
// ├── crates/jcode-base/src/provider/state.rs
// ├── crates/jcode-base/src/provider/tests/catalog_memo.rs
// ├── crates/jcode-provider-openai-runtime/src/account_binding_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_credentials.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/account_refresh.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/accounts_overlay_regressions.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/accounts_persistent_workflow.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/remote_account_switch_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/usage_details.rs
// ├── crates/jcode-tui/src/tui/app/tests/local_account_route_pins.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_sim.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_failover_routes_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/provider_route_picker_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/out_of_credit_tests.rs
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

#[cfg(test)]
use status_cache::{
    AUTH_STATUS_CACHE, AUTH_STATUS_CACHE_TTL_SECS, AUTH_STATUS_FAST_CACHE, auth_cache_home_key,
};
pub use status_cache::{auth_status_generation, bump_auth_status_generation_for_tests};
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

use crate::provider_catalog::LoginProviderAuthStateKey;
use crate::provider_catalog::LoginProviderDescriptor;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;

/// Per-process cache for command existence lookups.
/// CLI tools don't get installed/uninstalled while jcode is running, so caching
/// indefinitely per process is correct and avoids repeated PATH scans.
static COMMAND_EXISTS_CACHE: std::sync::LazyLock<Mutex<HashMap<String, bool>>> =
    std::sync::LazyLock::new(|| Mutex::new(HashMap::new()));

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

impl AuthStatus {
    /// Returns true if at least one provider has usable credentials.
    pub fn has_any_available(&self) -> bool {
        self.anthropic.state == AuthState::Available
            || self.jcode == AuthState::Available
            || self.openai == AuthState::Available
            || self.openrouter == AuthState::Available
            || self.azure == AuthState::Available
            || self.bedrock == AuthState::Available
            || self.copilot == AuthState::Available
            || self.antigravity == AuthState::Available
            || self.gemini == AuthState::Available
            || self.cursor == AuthState::Available
            || self.grok_build == AuthState::Available
            || self.claude_code == AuthState::Available
            || self.openai_compatible_any == AuthState::Available
    }

    /// Emit a structured, non-secret snapshot of which providers currently have
    /// credentials configured. This is the single best line to ask a user to
    /// share when debugging "my model picker is empty / only OpenAI+Anthropic
    /// show / login silently failed" reports: it records, per provider, whether
    /// jcode believes credentials are available/expired/missing without leaking
    /// any token or key material.
    ///
    /// `surface` describes where the snapshot was taken from (for example
    /// `model_picker`, `auth_changed`, `catalog_refresh`) so logs can be
    /// correlated with the user action that triggered them.
    pub fn log_snapshot(&self, surface: &str) {
        crate::logging::event_info(
            "auth_status_snapshot",
            vec![
                ("surface", surface.to_string()),
                ("any_available", self.has_any_available().to_string()),
                ("jcode", self.jcode.label().to_string()),
                ("anthropic", self.anthropic.state.label().to_string()),
                ("anthropic_oauth", self.anthropic.has_oauth.to_string()),
                ("anthropic_api", self.anthropic.has_api_key.to_string()),
                ("openai", self.openai.label().to_string()),
                ("openai_oauth", self.openai_has_oauth.to_string()),
                ("openai_api", self.openai_has_api_key.to_string()),
                ("openrouter", self.openrouter.label().to_string()),
                ("azure", self.azure.label().to_string()),
                ("azure_api", self.azure_has_api_key.to_string()),
                ("azure_entra", self.azure_uses_entra.to_string()),
                ("bedrock", self.bedrock.label().to_string()),
                ("copilot", self.copilot.label().to_string()),
                ("copilot_cred", self.copilot_has_api_token.to_string()),
                ("antigravity", self.antigravity.label().to_string()),
                ("gemini", self.gemini.label().to_string()),
                ("cursor", self.cursor.label().to_string()),
                ("grok_build", self.grok_build.label().to_string()),
                ("claude_code", self.claude_code.label().to_string()),
            ],
        );
    }

    pub fn has_any_untrusted_external_auth() -> bool {
        crate::auth::codex::has_unconsented_legacy_credentials()
            || crate::auth::claude::has_unconsented_external_auth().is_some()
            || crate::auth::claude::has_unconsented_native_auth()
            || crate::auth::external::has_any_unconsented_external_auth()
            || crate::auth::gemini::has_unconsented_cli_auth()
            || crate::auth::copilot::has_unconsented_external_auth().is_some()
            || crate::auth::cursor::has_unconsented_external_auth().is_some()
    }

    pub fn state_for_key(&self, key: LoginProviderAuthStateKey) -> AuthState {
        match key {
            LoginProviderAuthStateKey::ExternalImport => {
                if Self::has_any_untrusted_external_auth() {
                    AuthState::Available
                } else {
                    AuthState::NotConfigured
                }
            }
            LoginProviderAuthStateKey::Jcode => self.jcode,
            LoginProviderAuthStateKey::Anthropic => self.anthropic.state,
            LoginProviderAuthStateKey::OpenAi => self.openai,
            LoginProviderAuthStateKey::Azure => self.azure,
            LoginProviderAuthStateKey::Bedrock => self.bedrock,
            LoginProviderAuthStateKey::OpenRouterLike => self.openrouter,
            LoginProviderAuthStateKey::Copilot => self.copilot,
            LoginProviderAuthStateKey::Antigravity => self.antigravity,
            LoginProviderAuthStateKey::Gemini => self.gemini,
            LoginProviderAuthStateKey::Cursor => self.cursor,
            LoginProviderAuthStateKey::GrokBuild => self.grok_build,
            LoginProviderAuthStateKey::ClaudeCode => self.claude_code,
            LoginProviderAuthStateKey::Google => self.google,
        }
    }

    pub fn state_for_provider(&self, provider: LoginProviderDescriptor) -> AuthState {
        match provider.target {
            crate::provider_catalog::LoginProviderTarget::AutoImport => {
                if Self::has_any_untrusted_external_auth() {
                    AuthState::Available
                } else {
                    AuthState::NotConfigured
                }
            }
            crate::provider_catalog::LoginProviderTarget::Jcode => {
                if crate::subscription_catalog::has_credentials() {
                    AuthState::Available
                } else {
                    AuthState::NotConfigured
                }
            }
            crate::provider_catalog::LoginProviderTarget::OpenRouter => {
                if api_key_available("OPENROUTER_API_KEY", "openrouter.env") {
                    AuthState::Available
                } else {
                    AuthState::NotConfigured
                }
            }
            crate::provider_catalog::LoginProviderTarget::OpenAiApiKey => {
                if api_key_available("OPENAI_API_KEY", "openai.env") {
                    AuthState::Available
                } else {
                    AuthState::NotConfigured
                }
            }
            // The `anthropic-api` login provider is the *API-key* path. It must
            // report on the presence of an Anthropic API key alone, never borrow
            // the OAuth/subscription credential's availability (that is the
            // separate `claude` provider). Sharing `auth_state_key::Anthropic`
            // previously made this provider claim "available / OAuth + API key"
            // even with zero API key configured, which then failed at request
            // time because API-key mode never falls back to OAuth.
            crate::provider_catalog::LoginProviderTarget::ClaudeApiKey => {
                if api_key_available("ANTHROPIC_API_KEY", "anthropic.env") {
                    AuthState::Available
                } else {
                    AuthState::NotConfigured
                }
            }
            // The `claude` login provider is the *OAuth/subscription* path: the
            // mirror image of the `anthropic-api` rule above. It must report on
            // the OAuth credential alone, never borrow the API key's
            // availability, so the two rows never blur into one ambiguous
            // "OAuth + API key" answer.
            crate::provider_catalog::LoginProviderTarget::Claude => self.anthropic.oauth_state,
            // Same split for OpenAI: `openai` is the ChatGPT/Codex OAuth login,
            // `openai-api` (handled above) is the API-key login.
            crate::provider_catalog::LoginProviderTarget::OpenAi => self.openai_oauth_state,
            crate::provider_catalog::LoginProviderTarget::Bedrock => {
                if crate::provider::bedrock::BedrockProvider::has_credentials() {
                    AuthState::Available
                } else {
                    AuthState::NotConfigured
                }
            }
            crate::provider_catalog::LoginProviderTarget::GrokBuild => self.grok_build,
            crate::provider_catalog::LoginProviderTarget::ClaudeCode => self.claude_code,
            crate::provider_catalog::LoginProviderTarget::OpenAiCompatible(profile) => {
                if crate::provider_catalog::openai_compatible_profile_is_configured(profile) {
                    AuthState::Available
                } else {
                    AuthState::NotConfigured
                }
            }
            _ => self.state_for_key(provider.auth_state_key),
        }
    }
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

fn env_var_nonempty(key: &str) -> bool {
    jcode_env::var(key)
        .ok()
        .map(|value| !value.trim().is_empty())
        .unwrap_or(false)
}

fn config_file_has_key(file_name: &str, env_key: &str) -> bool {
    let Ok(config_dir) = crate::storage::app_config_dir() else {
        return false;
    };
    let path = config_dir.join(file_name);
    config_file_contains_assignment(&path, env_key)
}

fn config_file_contains_assignment(path: &Path, env_key: &str) -> bool {
    let Ok(content) = std::fs::read_to_string(path) else {
        return false;
    };
    let prefix = format!("{env_key}=");
    content.lines().any(|line| {
        line.strip_prefix(&prefix)
            .map(|value| !value.trim().trim_matches('"').trim_matches('\'').is_empty())
            .unwrap_or(false)
    })
}

fn api_key_available(env_key: &str, file_name: &str) -> bool {
    crate::provider_catalog::load_api_key_from_env_or_config(env_key, file_name).is_some()
}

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
#[path = "tests.rs"]
mod tests;

#[cfg(test)]
#[path = "account_pin_tests.rs"]
mod account_pin_tests;

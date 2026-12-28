// Purpose: Expose login, refresh and Claude profile entry points and generate PKCE and state values.
// Invariants: Scope test endpoint overrides to supported builds and let refresh transactions finish after cancellation.
// Outbound module/file tree:
// crates/jcode-base/src/auth/oauth.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/claude_cli_completion.rs
// ├── crates/jcode-base/src/auth/claude_refresh_entrypoints.rs
// ├── crates/jcode-base/src/auth/claude_refresh_transaction.rs
// ├── crates/jcode-base/src/auth/oauth/claude_login.rs
// ├── crates/jcode-base/src/auth/oauth/claude_profile.rs
// ├── crates/jcode-base/src/auth/oauth/claude_records.rs
// ├── crates/jcode-base/src/auth/oauth/claude_tokens.rs
// ├── crates/jcode-base/src/auth/oauth/openai_login_helpers.rs
// ├── crates/jcode-base/src/auth/oauth/openai_tokens.rs
// ├── crates/jcode-base/src/auth/oauth/types.rs
// ├── crates/jcode-base/src/auth/oauth_callback_io.rs
// ├── crates/jcode-base/src/auth/oauth_refresh_cas_tests.rs
// ├── crates/jcode-base/src/auth/oauth_source_refresh.rs
// ├── crates/jcode-base/src/auth/oauth_tests/mod.rs
// ├── crates/jcode-base/src/auth/oauth_tests/request_helpers.rs
// ├── crates/jcode-base/src/auth/openai_refresh_pin.rs
// ├── external: anyhow [runtime]
// ├── external: base64 [runtime]
// ├── external: hex [runtime]
// ├── external: rand [runtime]
// ├── external: serde [runtime]
// ├── external: sha2 [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/oauth.rs
// ├── crates/jcode-app-core/src/serverless_client_helpers_01.rs
// ├── crates/jcode-base/src/account_login/local_identity.rs
// ├── crates/jcode-base/src/auth/account_pin_tests.rs
// ├── crates/jcode-base/src/auth/antigravity/login.rs
// ├── crates/jcode-base/src/auth/claude_external_refresh_tests.rs
// ├── crates/jcode-base/src/auth/claude_refresh_entrypoints.rs
// ├── crates/jcode-base/src/auth/claude_refresh_transaction_tests.rs
// ├── crates/jcode-base/src/auth/claude_shared_grant_tests.rs
// ├── crates/jcode-base/src/auth/gemini/login.rs
// ├── crates/jcode-base/src/auth/google/login.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/auth/oauth/claude_login.rs
// ├── crates/jcode-base/src/auth/oauth/claude_profile.rs
// ├── crates/jcode-base/src/auth/oauth/claude_tokens.rs
// ├── crates/jcode-base/src/auth/oauth/openai_login_helpers.rs
// ├── crates/jcode-base/src/auth/oauth/openai_tokens.rs
// ├── crates/jcode-base/src/auth/oauth_callback_io.rs
// ├── crates/jcode-base/src/auth/oauth_refresh_cas_tests.rs
// ├── crates/jcode-base/src/auth/oauth_source_refresh.rs
// ├── crates/jcode-base/src/auth/oauth_tests/basic.rs
// ├── crates/jcode-base/src/auth/oauth_tests/flow.rs
// ├── crates/jcode-base/src/auth/oauth_tests/flow/exchange.rs
// ├── crates/jcode-base/src/auth/oauth_tests/flow/refresh.rs
// ├── crates/jcode-base/src/auth/oauth_tests/openai_device_code.rs
// ├── crates/jcode-base/src/auth/oauth_tests/request_helpers.rs
// ├── crates/jcode-base/src/provider/startup/bootstrap.rs
// ├── crates/jcode-base/tests/login_qr_integration.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_credentials.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_credentials_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime/stream_runtime_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/account_refresh.rs
// ├── crates/jcode-tui/src/tui/app/auth/claude_oauth.rs
// ├── crates/jcode-tui/src/tui/app/auth/google_oauth.rs
// ├── crates/jcode-tui/src/tui/app/auth/openai_oauth.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_management.rs
// ├── crates/jcode-tui/src/tui/app/auth_login_exchange.rs
// ├── src/cli/login/scriptable/complete_oauth.rs
// ├── src/cli/login/scriptable/pending.rs
// ├── src/cli/login/scriptable/start.rs
// ├── src/cli/login/tests/claude_identity.rs
// └── src/cli/login/vendor_flows.rs
use crate::auth::claude as claude_auth;
use anyhow::Result;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::{BufRead, BufReader, IsTerminal, Write};
use std::net::TcpListener;
use std::time::Duration;

/// Claude Code OAuth configuration
pub mod claude {
    pub const CLIENT_ID: &str = "9d1c250a-e61b-44d9-88ed-5944d1962f5e";
    /// Claude Code uses the Claude.ai OAuth surface for tokens that can call
    /// `/v1/messages` with the `user:inference` scope. The platform/console
    /// authorize endpoint can mint tokens that refresh successfully but are not
    /// accepted by the inference API.
    pub const AUTHORIZE_URL: &str = "https://claude.com/cai/oauth/authorize";
    pub const CONSOLE_AUTHORIZE_URL: &str = "https://platform.claude.com/oauth/authorize";
    pub const CLAUDE_AI_AUTHORIZE_URL: &str = "https://claude.com/cai/oauth/authorize";
    pub const TOKEN_URL: &str = "https://platform.claude.com/v1/oauth/token";
    pub const REDIRECT_URI: &str = "https://platform.claude.com/oauth/code/callback";
    pub const LEGACY_REDIRECT_URI: &str = "https://console.anthropic.com/oauth/code/callback";
    pub const PROFILE_URL: &str = "https://api.anthropic.com/api/oauth/profile";
    pub const SCOPES: &str = "org:create_api_key user:profile user:inference user:sessions:claude_code user:mcp_servers user:file_upload";
    pub const REFRESH_SCOPES: &str =
        "user:profile user:inference user:sessions:claude_code user:mcp_servers user:file_upload";
}

const CLAUDE_TOKEN_TIMEOUT_SECS: u64 = 15;

/// Test-only token endpoint overrides so refresh paths can hit a local mock.
#[cfg(any(test, feature = "test-support"))]
static TOKEN_URL_OVERRIDES: std::sync::RwLock<[Option<String>; 3]> =
    std::sync::RwLock::new([None, None, None]);

/// Which login endpoint a test override applies to.
#[cfg(any(test, feature = "test-support"))]
#[derive(Debug, Clone, Copy)]
pub enum TokenUrlProvider {
    Claude,
    OpenAi,
    /// Tells whose login a Claude token is.
    ClaudeProfile,
}

/// Point Claude or OpenAI logins and token refreshes at `url`.
#[cfg(any(test, feature = "test-support"))]
pub fn set_token_url_override_for_tests(provider: TokenUrlProvider, url: Option<String>) {
    TOKEN_URL_OVERRIDES
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())[provider as usize] = url;
}

#[cfg(any(test, feature = "test-support"))]
fn url_override(provider: TokenUrlProvider) -> Option<String> {
    TOKEN_URL_OVERRIDES
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())[provider as usize]
        .clone()
}

fn claude_token_url() -> String {
    #[cfg(any(test, feature = "test-support"))]
    if let Some(url) = url_override(TokenUrlProvider::Claude) {
        return url;
    }
    claude::TOKEN_URL.to_string()
}

fn claude_profile_url() -> String {
    #[cfg(any(test, feature = "test-support"))]
    if let Some(url) = url_override(TokenUrlProvider::ClaudeProfile) {
        return url;
    }
    claude::PROFILE_URL.to_string()
}

fn openai_token_url() -> String {
    #[cfg(any(test, feature = "test-support"))]
    if let Some(url) = url_override(TokenUrlProvider::OpenAi) {
        return url;
    }
    openai::TOKEN_URL.to_string()
}

/// OpenAI Codex OAuth configuration
pub mod openai {
    pub const CLIENT_ID: &str = "app_EMoamEEZ73f0CkXaXp7hrann";
    pub const AUTHORIZE_URL: &str = "https://auth.openai.com/oauth/authorize";
    pub const TOKEN_URL: &str = "https://auth.openai.com/oauth/token";
    pub const DEFAULT_PORT: u16 = 1455;
    pub const CALLBACK_PATH: &str = "/auth/callback";
    pub const SCOPES: &str =
        "openid profile email offline_access api.connectors.read api.connectors.invoke";

    /// Device-code login (the `codex login --device-auth` flow). Works on
    /// machines without a browser or a reachable localhost callback, such as
    /// a cloud VM driven from a phone.
    pub const AUTH_BASE: &str = "https://auth.openai.com";
    pub const DEVICE_VERIFICATION_URL: &str = "https://auth.openai.com/codex/device";
    pub const DEVICE_REDIRECT_URI: &str = "https://auth.openai.com/deviceauth/callback";

    pub fn redirect_uri(port: u16) -> String {
        format!("http://localhost:{}{}", port, CALLBACK_PATH)
    }

    pub fn default_redirect_uri() -> String {
        redirect_uri(DEFAULT_PORT)
    }
}

mod types;
pub use types::OAuthTokens;

mod claude_login;
mod claude_records;
mod claude_tokens;
mod openai_tokens;

pub use claude_login::{
    claude_auth_url, claude_redirect_uri_for_input, exchange_claude_code, login_claude,
    parse_callback_input_with_state,
};
use claude_tokens::request_claude_token_refresh;
pub use claude_tokens::{
    claude_scopes_have_inference, load_claude_tokens, load_claude_tokens_for_account,
    save_claude_login,
};
pub use openai_tokens::{
    OPENAI_REFRESH_TIMEOUT, refresh_openai_tokens, refresh_openai_tokens_for_account,
    save_openai_tokens, save_openai_tokens_for_account,
};

#[cfg(test)]
use claude_login::{exchange_claude_code_at_url, parse_claude_code_input};

#[cfg(test)]
use claude_tokens::{claude_refresh_error_is_invalid_scope, ensure_claude_inference_scope};

#[cfg(test)]
use openai_tokens::{refresh_openai_tokens_at, refresh_openai_tokens_with, stored_openai_tokens};

/// Generate PKCE code verifier and challenge
fn generate_pkce() -> (String, String) {
    use rand::Rng;
    const CHARSET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    let mut rng = rand::rng();
    let verifier: String = (0..64)
        .map(|_| {
            let idx = rng.random_range(0..CHARSET.len());
            CHARSET[idx] as char
        })
        .collect();

    let mut hasher = Sha256::new();
    hasher.update(verifier.as_bytes());
    let hash = hasher.finalize();
    let challenge = URL_SAFE_NO_PAD.encode(hash);

    (verifier, challenge)
}

/// Generate random state for CSRF protection
fn generate_state() -> String {
    let bytes: [u8; 16] = rand::random();
    hex::encode(bytes)
}

pub fn generate_pkce_public() -> (String, String) {
    generate_pkce()
}

pub fn generate_state_public() -> String {
    generate_state()
}

const CALLBACK_READ_TIMEOUT_SECS: u64 = 5;

#[path = "oauth_callback_io.rs"]
mod callback_io;

pub use callback_io::{
    bind_callback_listener, wait_for_callback, wait_for_callback_async,
    wait_for_callback_async_on_listener,
};
#[path = "oauth/openai_login_helpers.rs"]
mod openai_login_helpers;
pub use openai_login_helpers::{
    OpenAiDeviceCode, callback_listener_available, exchange_openai_callback_input,
    exchange_openai_code, finish_openai_device_login, finish_openai_device_login_at, login_openai,
    openai_auth_url, openai_auth_url_with_prompt, poll_openai_device_login_at,
    start_openai_device_login, start_openai_device_login_at,
};
mod claude_profile;
pub(crate) use claude_profile::prefetch_missing_claude_subscription_metadata;
#[cfg(test)]
use claude_profile::{
    CLAUDE_PROFILE_PREFETCH_INTERVAL, ClaudeProfilePrefetchAttempts, ClaudeProfileResponse,
    fetch_claude_profile_at_url, reserve_claude_profile_prefetch, update_claude_account_profile,
};
pub use claude_profile::{ClaudeLoginProfile, fetch_claude_login_profile};
/// Refresh the currently selected Claude login without changing its credential source.
#[path = "claude_refresh_entrypoints.rs"]
mod claude_refresh_entrypoints;
#[cfg(test)]
pub(crate) use claude_refresh_entrypoints::refresh_claude_source_owned_with;
pub use claude_refresh_entrypoints::{
    refresh_claude_tokens, refresh_claude_tokens_for_account, refresh_claude_tokens_from_source,
    refresh_claude_tokens_scoped,
};
/// Run a refresh transaction so that dropping the caller cannot interrupt it.
///
/// OpenAI rotates refresh tokens. Once the token endpoint has been asked to
/// rotate, cancelling between "rotated tokens received" and "rotated tokens
/// persisted" would leave only the now-dead refresh token on disk. The
/// transaction therefore runs as its own task: the caller may stop waiting,
/// but the task finishes persistence (and releases the per-account refresh
/// lock) on its own. It is not an unbounded detached task: its only network
/// wait is capped by the refresh deadline, and the remaining work is local.
pub async fn run_refresh_transaction<T, F>(transaction: F) -> Result<T>
where
    T: Send + 'static,
    F: std::future::Future<Output = Result<T>> + Send + 'static,
{
    let transaction = crate::auth::claude_cli_completion::inherit_validation_refreshes(transaction);
    match tokio::runtime::Handle::try_current() {
        Ok(handle) => handle
            .spawn(transaction)
            .await
            .map_err(|err| anyhow::anyhow!("OAuth token refresh task failed: {err}"))?,
        Err(_) => transaction.await,
    }
}

#[cfg(test)]
#[path = "oauth_tests/request_helpers.rs"]
mod request_helpers;

#[cfg(test)]
#[path = "oauth_refresh_cas_tests.rs"]
mod refresh_cas_tests;
#[cfg(test)]
use request_helpers::*;

#[cfg(test)]
#[path = "oauth_tests/mod.rs"]
mod tests;

#[path = "claude_refresh_transaction.rs"]
mod claude_refresh_cas;
#[path = "oauth_source_refresh.rs"]
mod source_refresh;
pub use source_refresh::{
    refresh_claude_tokens_for_source, refresh_openai_tokens_for_source,
    refresh_openai_tokens_scoped,
};
#[path = "openai_refresh_pin.rs"]
mod openai_refresh_cas;

#[cfg(any(test, feature = "test-support"))]
pub use claude_refresh_cas::refresh_selected_with as refresh_claude_tokens_with_request;

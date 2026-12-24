// Purpose: Define the experimental Muse login contract, redacted credential types and bounded HTTP client.
// Invariants: Require explicit opt-in, suppress redirects and keep device codes, API keys and access tokens out of debug output.
// Outbound module/file tree:
// crates/jcode-base/src/auth/muse.rs
// ├── crates/jcode-base/src/auth/muse/device.rs
// ├── crates/jcode-base/src/auth/muse/store.rs
// ├── crates/jcode-base/src/auth/muse_tests.rs
// ├── external: anyhow [runtime]
// ├── external: jcode_env [runtime]
// ├── external: jcode_provider_core [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/muse.rs
// ├── crates/jcode-app-core/src/server/runtime_special_commands.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/auth/muse/device.rs
// ├── crates/jcode-base/src/auth/muse/store.rs
// ├── crates/jcode-base/src/auth/muse_tests.rs
// ├── crates/jcode-base/src/auth/muse_tests/polling.rs
// ├── crates/jcode-base/src/auth/muse_tests/refresh.rs
// ├── crates/jcode-base/src/auth/status_detail.rs
// ├── crates/jcode-base/src/provider_catalog/profile_credentials.rs
// ├── crates/jcode-base/src/provider_catalog_muse_tests.rs
// ├── crates/jcode-base/src/usage/api_keys.rs
// ├── crates/jcode-base/src/usage/tasks.rs
// ├── crates/jcode-provider-openrouter-runtime/src/muse_native_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openai_compatible_runtime.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_provider_impl.rs
// ├── crates/jcode-tui/src/tui/app/auth/auth_muse.rs
// ├── crates/jcode-tui/src/tui/app/auth/completion.rs
// ├── crates/jcode-tui/src/tui/app/auth/muse_stale_tests.rs
// ├── crates/jcode-tui/src/tui/app/auth/muse_tests.rs
// ├── crates/jcode-tui/src/tui/app/auth_types.rs
// ├── src/cli/login/scriptable/complete_device.rs
// ├── src/cli/login/scriptable/start.rs
// └── src/cli/login/tests/muse_login.rs
//! Experimental native Muse subscription login (device flow + observed mint).
//!
//! This module is explicitly **experimental** and is not Meta-supported. It
//! implements the RFC 8628 device authorization flow against the same public
//! first-party endpoints the official `muse` launcher script uses, then
//! exchanges the resulting device OAuth access token for a subscription API
//! key using the *observed* community-client mint contract described below.
//!
//! ## Verified sources
//!
//! - Official launcher `/root/.local/bin/muse` (bash): `auth_url`,
//!   `client_id`, `authorization_endpoint`, `token_endpoint`,
//!   `device_code_grant`, redirect refusal, timeouts, and poll-loop error
//!   handling are mirrored 1:1 from that script. The launcher itself contains
//!   **no** mint endpoint string (the compiled CLI likely constructs it), so
//!   the mint step below is NOT verified against a first-party binary.
//! - Observed mint contract (community client mirroring the launcher):
//!   `POST https://api.meta.ai/muse-code/key` with `Authorization: Bearer
//!   <device access token>`, `Content-Type: application/json`, body `{}`.
//!   Response carries `api_key`, `base_url`, and subscription/billing flags.
//!   Source:
//!   `https://github.com/danzilberdan/opencode-muse` (`src/oauth.ts`,
//!   `src/constants.ts`). Treat as an observed contract, not an official
//!   guarantee: it can change or break without notice.
//!
//! ## Safety rules enforced here
//!
//! - Gated behind `JCODE_EXPERIMENTAL_MUSE_SUBSCRIPTION=1`
//!   ([`ensure_enabled`]); every network or mutating entry point refuses to
//!   run without it.
//! - HTTP redirects are disabled and requests are bounded by timeouts.
//! - Errors never include response bodies or credential material.
//! - `verification_uri` must be `https://auth.meta.com/...`; the minted
//!   `base_url` must equal exactly `https://api.meta.ai/v1`.
//! - Subscription gates fail closed: the key is only persisted when the mint
//!   response reports `is_subs_active == true` **and** `require_payment ==
//!   false`. Absent billing flags also fail closed. There is deliberately
//!   **no** pay-as-you-go / env-var fallback in this module; the
//!   `is_subs_active` flag is self-reported server metadata, not
//!   independently verified billing settlement, so the guarantee here is
//!   only that no key is persisted without an explicit active-subscription
//!   signal.
//! - Credentials live in Jcode's own file (`muse_subscription.json` under
//!   `JCODE_HOME`), never in Muse's files. [`std::fmt::Debug`] redacts
//!   secrets.
//!
//! No live Meta credentials are used by this module's tests: every test talks
//! to a loopback stub only.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use std::time::Duration;

/// Builtin compatible-profile id for the Muse subscription route.
pub const PROFILE_ID: &str = "muse-subscription";
/// Metadata hint: env var name a compatible profile would use. This is a
/// hint only; the stored JSON file is the source of truth and there is no
/// pay-as-you-go env fallback.
pub const API_KEY_ENV: &str = "JCODE_MUSE_SUBSCRIPTION_API_KEY";
/// Metadata hint: config file name a compatible profile would use. Hint only.
pub const ENV_FILE: &str = "muse-subscription.env";
/// Opt-in gate: every network or mutating function requires this to be `1`.
pub const EXPERIMENTAL_ENV_VAR: &str = "JCODE_EXPERIMENTAL_MUSE_SUBSCRIPTION";

/// Public OAuth client id shipped inside the official `muse` launcher. This is
/// a public constant, not a secret (numeric public client id).
pub const MUSE_CLIENT_ID: &str = "1031625952748946"; // gitleaks:allow
/// First-party OAuth host from the official launcher.
pub const AUTH_HOST: &str = "https://auth.meta.com";
const DEVICE_AUTHORIZATION_PATH: &str = "/oidc/device/authorization/";
const DEVICE_TOKEN_PATH: &str = "/oidc/device/token/";
const DEVICE_CODE_GRANT: &str = "urn:ietf:params:oauth:grant-type:device_code";
/// Observed mint endpoint (community-client contract, see module docs).
pub const MINT_URL: &str = "https://api.meta.ai/muse-code/key";
/// The only API base URL ever accepted from a mint response.
pub const EXPECTED_API_BASE_URL: &str = "https://api.meta.ai/v1";

/// Jcode-owned credential file name (under `JCODE_HOME`), never a Muse file.
const CREDENTIALS_FILE_NAME: &str = "muse_subscription.json";

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_BODY_LEN: usize = 64 * 1024;
/// Observed client re-mint checkpoint: daily re-mint with a safety window.
/// This is client policy, not server-declared expiry.
const MINT_TTL_MS: i64 = 24 * 60 * 60 * 1000;
const REFRESH_SAFETY_WINDOW_MS: i64 = 5 * 60 * 1000;

/// Warning surfaced before any experimental Muse subscription auth runs.
///
/// Covers the experimental status, the CLI-only billing uncertainty, and that
/// no local Muse CLI install is needed for this flow.
pub fn experimental_warning_message() -> &'static str {
    "Muse subscription login is EXPERIMENTAL and is not supported by Meta: \
     it reimplements the official launcher's public device flow plus an \
     observed (community-client) key-mint step that may change or break \
     without notice. Meta may restrict or block this kind of access at any \
     time, and subscription coverage here is unverified: this flow never \
     claims guaranteed subscription coverage and offers no billing support, \
     so a subscription that requires payment cannot be used. No local Muse \
     CLI install is needed. Set JCODE_EXPERIMENTAL_MUSE_SUBSCRIPTION=1 to \
     opt in."
}

/// Require the experimental opt-in. Every network or mutating entry point
/// calls this first.
pub fn ensure_enabled() -> Result<()> {
    let enabled = jcode_env::var(EXPERIMENTAL_ENV_VAR)
        .map(|value| value.trim() == "1")
        .unwrap_or(false);
    if enabled {
        return Ok(());
    }
    anyhow::bail!(
        "Muse subscription login is experimental and disabled. {}. \
         To opt in, set {}=1.",
        experimental_warning_message(),
        EXPERIMENTAL_ENV_VAR
    )
}

/// Short-lived HTTP client: redirects disabled, timeouts bounded.
///
/// Callers that already own a client may pass their own to
/// [`begin_login`]/[`poll_login`], but that client must also disable
/// redirects; prefer this constructor.
pub fn http_client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        // Meta's device-authorization endpoint answers a request with no
        // `User-Agent` with `302 -> facebook.com/unsupportedbrowser` instead of
        // the challenge JSON. Since this client deliberately does not follow
        // redirects, omitting the header made the login impossible. A plain
        // application user-agent is accepted; browser-like ones are rejected
        // with HTTP 400. Verified against the live endpoint.
        .user_agent(jcode_provider_core::JCODE_USER_AGENT)
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(REQUEST_TIMEOUT)
        .build()
        .context("Failed to build Muse subscription HTTP client")
}

/// Device authorization challenge returned by [`begin_login`].
///
/// Field-for-field compatible with the scriptable-pending shape the CLI
/// persists: all fields are public and (de)serializable. [`std::fmt::Debug`]
/// redacts `device_code` (long-lived secret material) while leaving
/// `user_code` visible for diagnostics.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceChallenge {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    pub verification_uri_complete: Option<String>,
    /// Seconds until the device code expires (clamped to 60..=1800).
    pub expires_in: i64,
    /// Poll interval in seconds: 1..=3600 enforced in [`begin_login`]
    /// (defaults to 5 when the server omits it).
    pub interval: u64,
}

impl std::fmt::Debug for DeviceChallenge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeviceChallenge")
            .field("device_code", &"[REDACTED]")
            .field("user_code", &self.user_code)
            .field("verification_uri", &self.verification_uri)
            .field("verification_uri_complete", &self.verification_uri_complete)
            .field("expires_in", &self.expires_in)
            .field("interval", &self.interval)
            .finish()
    }
}

/// Single poll attempt outcome. [`poll_login`] performs exactly one token
/// request and never sleeps; the caller loops honoring `interval`.
#[derive(Debug, Clone)]
#[allow(clippy::large_enum_variant)] // One-shot poll result, never stored in bulk.
pub enum PollOutcome {
    /// User has not approved yet; poll again after `interval` seconds.
    Pending,
    /// Server asked us to back off; poll again after `retry_after` seconds.
    SlowDown { retry_after: u64 },
    /// Approved. The minted credentials are not persisted by polling, and the caller
    /// must call [`save_credentials`] explicitly after its own cancellation checks.
    Approved(MuseCredentials),
    /// The user denied the request.
    Denied,
    /// The device code expired before approval.
    Expired,
}

/// Last-known subscription usage snapshot stored alongside the mint.
///
/// Display-only: [`usage_summary`] labels it as a snapshot, never live data.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SubsUsage {
    #[serde(default)]
    pub window_used_percent: Option<f64>,
    #[serde(default)]
    pub window_duration_mins: Option<i64>,
    #[serde(default)]
    pub window_resets_at: Option<i64>,
    #[serde(default)]
    pub weekly_used_percent: Option<f64>,
    #[serde(default)]
    pub weekly_resets_at: Option<i64>,
    #[serde(default)]
    pub tier: Option<String>,
}

/// Stored Muse subscription credentials (Jcode-owned file).
///
/// [`std::fmt::Debug`] is redacted: neither the API key nor the OAuth access
/// token is ever printed.
#[derive(Clone, Serialize, Deserialize)]
pub struct MuseCredentials {
    pub api_key: String,
    pub access_token: String,
    pub base_url: String,
    #[serde(default)]
    pub user_email: Option<String>,
    #[serde(default)]
    pub user_full_name: Option<String>,
    pub is_subs_active: bool,
    /// Unix millis when the key was minted (client-side re-mint checkpoint).
    pub minted_at_ms: i64,
    #[serde(default)]
    pub subs_usage: Option<SubsUsage>,
}

impl std::fmt::Debug for MuseCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MuseCredentials")
            .field("api_key", &"[REDACTED]")
            .field("access_token", &"[REDACTED]")
            .field("base_url", &self.base_url)
            .field("user_email", &self.user_email)
            .field("user_full_name", &self.user_full_name)
            .field("is_subs_active", &self.is_subs_active)
            .field("minted_at_ms", &self.minted_at_ms)
            .field("subs_usage", &self.subs_usage)
            .finish()
    }
}

mod device;
pub use device::*;

mod store;
pub use store::*;

#[cfg(test)]
#[path = "muse_tests.rs"]
mod tests;

// Purpose: Read hosted account entitlements, revoke keys and poll for activation.
// Invariants: Bound polling delays, require explicit entitlement and clear local sign-in state on sign-out.
// Outbound module/file tree:
// crates/jcode-base/src/subscription_api.rs
// ├── crates/jcode-base/src/subscription_api/billing.rs
// ├── crates/jcode-base/src/subscription_api/login.rs
// ├── crates/jcode-base/src/subscription_api/polling.rs
// ├── crates/jcode-base/src/subscription_api_tests.rs
// ├── crates/jcode-base/src/subscription_catalog.rs
// ├── crates/jcode-provider-core/src/lib_http_client.rs
// ├── external: Jcode account API [runtime]
// ├── external: anyhow [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/subscription_api.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_runtime.rs
// ├── crates/jcode-app-core/src/server/runtime_commands/dispatch.rs
// ├── crates/jcode-app-core/src/serverless_runtime/account_verifier.rs
// ├── crates/jcode-base/src/account_login.rs
// ├── crates/jcode-base/src/account_login/local_identity.rs
// ├── crates/jcode-base/src/jev/route_resolution.rs
// ├── crates/jcode-base/src/jev/transport.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-base/src/mobile_runner/cloud.rs
// ├── crates/jcode-base/src/mobile_runner_events.rs
// ├── crates/jcode-base/src/mobile_runner_local.rs
// ├── crates/jcode-base/src/mobile_runner_local_tests/session_actions.rs
// ├── crates/jcode-base/src/mobile_sync.rs
// ├── crates/jcode-base/src/mobile_sync/auto_enable.rs
// ├── crates/jcode-base/src/mobile_sync/http.rs
// ├── crates/jcode-base/src/mobile_sync_helpers_01.rs
// ├── crates/jcode-base/src/subscription_api/billing.rs
// ├── crates/jcode-base/src/subscription_api/login.rs
// ├── crates/jcode-base/src/subscription_api/login/device_authorization_request_tests.rs
// ├── crates/jcode-base/src/subscription_api/login/login_request_tests.rs
// ├── crates/jcode-base/src/subscription_api_tests.rs
// ├── crates/jcode-base/src/usage/subscription_reports.rs
// ├── crates/jcode-base/src/usage/tests/subscriptions.rs
// ├── crates/jcode-tui/src/tui/app/auth/jcode_account.rs
// ├── crates/jcode-tui/src/tui/app/auth_subscription_status.rs
// ├── crates/jcode-tui/src/tui/session_picker/cloud_preview/cache.rs
// └── crates/jcode-voice/src/lib.rs
//! Typed client for the Jcode account and hosted-model billing API.
//!
//! All bearer credentials are sent in authorization headers or JSON response
//! bodies. They are never placed in URLs, redirects, or diagnostic messages.

use crate::subscription_catalog::{self, JcodeTier};
use anyhow::{Context, Result};
use reqwest::{StatusCode, header::RETRY_AFTER};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::time::Duration;

/// Timeout for short account API requests used by the CLI and TUI.
pub const ME_FETCH_TIMEOUT: Duration = Duration::from_secs(5);
pub const DEVICE_REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
pub const ACTIVATION_TIMEOUT: Duration = Duration::from_secs(10 * 60);

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct SubscriptionUsage {
    #[serde(default)]
    pub used_usd: f64,
    /// User-selected monthly spending limit. `budget_usd` remains accepted for
    /// compatibility with account servers deployed before metered billing.
    #[serde(default, alias = "spend_limit_usd", alias = "limit_usd")]
    pub budget_usd: f64,
    /// Amount already collected in billing tranches this month.
    #[serde(default)]
    pub billed_usd: f64,
    /// Next usage amount at which a tranche will be collected, when supplied.
    #[serde(default)]
    pub next_charge_at_usd: Option<f64>,
    /// RFC 3339 timestamp for when the usage window resets.
    #[serde(default)]
    pub resets_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct SubscriptionCapabilities {
    #[serde(default)]
    pub voice_transcription: bool,
    /// Server-verified entitlement for mobile transcript sync.
    #[serde(default)]
    pub mobile_sync: bool,
    /// Server-verified entitlement and configured isolated build service.
    #[serde(default)]
    pub remote_compile: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SubscriptionMe {
    #[serde(default)]
    pub account_created_at_unix_s: Option<u64>,
    /// Explicit serverless entitlement from the authenticated account service.
    /// Never derive runtime hours from an inference spending cap or local tier.
    #[serde(default)]
    pub serverless: Option<ServerlessAllowance>,
    /// Older servers advertise no optional capabilities.
    #[serde(default)]
    pub capabilities: SubscriptionCapabilities,
    pub account_id: String,
    pub email: String,
    /// Stable wire tier value: "none", "plus", "pro", "max", "ultra", or "flagship".
    pub tier: String,
    pub status: String,
    #[serde(default)]
    pub usage: SubscriptionUsage,
    /// Optional stable public account-management URL. It must never contain a secret.
    #[serde(default)]
    pub manage_url: Option<String>,
    /// Daily included-feature allowances (memory recall, browser automation).
    /// Absent on older gateways or when the account is not entitled.
    #[serde(default)]
    pub jev_usage: Option<JevUsage>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ServerlessAllowance {
    pub limit_seconds: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct JevFeatureUsage {
    #[serde(default)]
    pub used: u64,
    #[serde(default)]
    pub limit: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct JevUsage {
    #[serde(default)]
    pub memory: JevFeatureUsage,
    #[serde(default)]
    pub browser: JevFeatureUsage,
    #[serde(default)]
    pub resets_at: Option<String>,
    #[serde(default)]
    pub upgrade_tier: Option<String>,
    #[serde(default)]
    pub upgrade_url: Option<String>,
}

impl SubscriptionMe {
    pub fn parsed_tier(&self) -> Option<JcodeTier> {
        JcodeTier::parse(&self.tier)
    }

    pub fn has_active_paid_plan(&self) -> bool {
        self.status.eq_ignore_ascii_case("active")
            && (self.usage.budget_usd > 0.0 || self.parsed_tier().is_some())
    }

    pub fn checkout_was_canceled(&self) -> bool {
        self.status.eq_ignore_ascii_case("canceled")
            || self.status.eq_ignore_ascii_case("cancelled")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceAuthorization {
    /// Secret used only in the token exchange request body.
    pub device_code: String,
    /// Public correlation identifier.
    pub flow_id: String,
    pub verification_uri: String,
    pub verification_uri_complete: String,
    pub expires_in: u64,
    pub interval: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovedAccountKey {
    pub api_key: String,
    pub account_id: String,
    pub email: String,
    pub tier: String,
    pub status: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenPollOutcome {
    Pending,
    SlowDown { retry_after: Option<Duration> },
    Approved(ApprovedAccountKey),
    Expired,
    Denied,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ActivationOutcome {
    Active(SubscriptionMe),
    Canceled(SubscriptionMe),
    TimedOut { last_error_was_offline: bool },
    Revoked,
    Denied,
}

/// Redacted API error. Response bodies and bearer values are never retained.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AccountApiError {
    Offline(String),
    Unauthorized,
    Forbidden,
    LegacyBackend,
    Http { status: u16, code: Option<String> },
    InvalidResponse(&'static str),
}

impl AccountApiError {
    pub fn is_temporary(&self) -> bool {
        matches!(self, Self::Offline(_))
            || matches!(self, Self::Http { status, .. } if *status >= 500)
    }
}

impl fmt::Display for AccountApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Offline(reason) => write!(f, "temporarily offline: {reason}"),
            Self::Unauthorized => write!(f, "the Jcode account key is revoked or expired"),
            Self::Forbidden => write!(f, "the Jcode account request was denied"),
            Self::LegacyBackend => write!(
                f,
                "the configured Jcode API uses the legacy email-based login contract; update the backend or use the current https://api.jcode.sh/v1 endpoint"
            ),
            Self::Http { status, code } => match code {
                Some(code) => write!(f, "Jcode account API returned HTTP {status} ({code})"),
                None => write!(f, "Jcode account API returned HTTP {status}"),
            },
            Self::InvalidResponse(detail) => {
                write!(
                    f,
                    "Jcode account API returned an invalid response: {detail}"
                )
            }
        }
    }
}

impl std::error::Error for AccountApiError {}

#[derive(Debug, Deserialize, Default)]
struct ErrorEnvelope {
    #[serde(default)]
    error: Option<ErrorField>,
    #[serde(default)]
    status: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum ErrorField {
    Code(String),
    Object { code: Option<String> },
}

impl ErrorEnvelope {
    fn code(&self) -> Option<String> {
        match &self.error {
            Some(ErrorField::Code(code)) => Some(code.clone()),
            Some(ErrorField::Object { code }) => code.clone(),
            None => self.status.clone(),
        }
    }
}

pub fn configured_api_base() -> String {
    subscription_catalog::configured_api_base()
        .unwrap_or_else(|| subscription_catalog::DEFAULT_JCODE_API_BASE.to_string())
        .trim_end_matches('/')
        .to_string()
}

fn endpoint_url(api_base: &str, path: &str) -> String {
    format!(
        "{}/{}",
        api_base.trim().trim_end_matches('/'),
        path.trim_start_matches('/')
    )
}

/// The `/v1/me` endpoint URL for the configured (or default) API base.
pub fn me_endpoint_url() -> String {
    endpoint_url(&configured_api_base(), "me")
}

fn offline(error: reqwest::Error) -> AccountApiError {
    // reqwest's display contains only the public endpoint URL here. Request and
    // response bodies, including device codes and API keys, are not included.
    AccountApiError::Offline(error.to_string())
}

fn error_code(body: &str) -> Option<String> {
    serde_json::from_str::<ErrorEnvelope>(body)
        .ok()
        .and_then(|error| error.code())
        .map(|code| code.chars().take(80).collect())
}

mod login;
pub use login::{
    EmailCodeStart, EmailCodeVerifyOutcome, poll_device_token_once, request_device_authorization,
    request_email_code, sign_in_with_token_proof, verify_email_code,
};
mod polling;
pub use polling::PollingBackoff;
mod billing;
pub use billing::{
    BillingActivation, BillingCredit, BillingPeriod, BillingStatus, PlanChange,
    billing_portal_url_with, change_plan_with, fetch_billing_with, set_monthly_hard_cap_with,
    start_subscription_checkout_with,
};

pub async fn fetch_subscription_me_with(
    client: &reqwest::Client,
    api_base: &str,
    api_key: &str,
) -> std::result::Result<SubscriptionMe, AccountApiError> {
    let response = client
        .get(endpoint_url(api_base, "me"))
        .bearer_auth(api_key)
        .timeout(ME_FETCH_TIMEOUT)
        .send()
        .await
        .map_err(offline)?;
    let status = response.status();
    let body = response.text().await.map_err(offline)?;
    if !status.is_success() {
        return Err(match status {
            StatusCode::UNAUTHORIZED => AccountApiError::Unauthorized,
            StatusCode::FORBIDDEN => AccountApiError::Forbidden,
            _ => AccountApiError::Http {
                status: status.as_u16(),
                code: error_code(&body),
            },
        });
    }
    let me: SubscriptionMe = serde_json::from_str(&body)
        .map_err(|_| AccountApiError::InvalidResponse("malformed /v1/me JSON"))?;
    if let Some(tier) = me.parsed_tier() {
        let _ = subscription_catalog::store_cached_tier(Some(tier));
    }
    Ok(me)
}

/// Fetch account status using the configured local credential.
pub async fn fetch_subscription_me() -> Result<SubscriptionMe> {
    let api_key = subscription_catalog::configured_api_key()
        .context("no Jcode account credential configured (run `jcode account login`)")?;
    fetch_subscription_me_with(
        &crate::provider::shared_http_client(),
        &configured_api_base(),
        &api_key,
    )
    .await
    .map_err(anyhow::Error::new)
}

pub async fn revoke_current_key(
    client: &reqwest::Client,
    api_base: &str,
    api_key: &str,
) -> std::result::Result<(), AccountApiError> {
    let response = client
        .delete(endpoint_url(api_base, "keys/current"))
        .bearer_auth(api_key)
        .timeout(ME_FETCH_TIMEOUT)
        .send()
        .await
        .map_err(offline)?;
    let status = response.status();
    if status.is_success() {
        return Ok(());
    }
    let body = response.text().await.map_err(offline)?;
    Err(match status {
        StatusCode::UNAUTHORIZED | StatusCode::NOT_FOUND => AccountApiError::Unauthorized,
        StatusCode::FORBIDDEN => AccountApiError::Forbidden,
        _ => AccountApiError::Http {
            status: status.as_u16(),
            code: error_code(&body),
        },
    })
}

/// How a sign-out finished. Local credentials are always cleared first-class;
/// remote revocation is best effort.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignOutOutcome {
    Revoked,
    AlreadyRevoked,
    NoCredential,
    /// Local credentials were cleared but the key could not be revoked.
    LocalOnly(String),
}

/// Revoke the current key (best effort) and clear local credentials.
pub async fn sign_out_current_account(client: &reqwest::Client) -> Result<SignOutOutcome> {
    let api_key = subscription_catalog::configured_api_key();
    let remote = match api_key.as_deref() {
        Some(key) => Some(revoke_current_key(client, &configured_api_base(), key).await),
        None => None,
    };
    subscription_catalog::clear_account_credentials()?;
    let _ = subscription_catalog::store_cached_tier(None);
    Ok(match remote {
        None => SignOutOutcome::NoCredential,
        Some(Ok(())) => SignOutOutcome::Revoked,
        Some(Err(AccountApiError::Unauthorized)) => SignOutOutcome::AlreadyRevoked,
        Some(Err(error)) => SignOutOutcome::LocalOnly(error.to_string()),
    })
}

/// Poll `/v1/me` after a successful token exchange until a paid plan becomes
/// active or a clear terminal/recovery state is reached.
pub async fn poll_for_paid_activation(
    client: &reqwest::Client,
    api_base: &str,
    api_key: &str,
    timeout: Duration,
    interval: Duration,
) -> ActivationOutcome {
    let deadline = tokio::time::Instant::now() + timeout;
    let mut backoff = PollingBackoff::new(interval.max(Duration::from_secs(1)));
    let mut last_error_was_offline;

    loop {
        match fetch_subscription_me_with(client, api_base, api_key).await {
            Ok(me) if me.has_active_paid_plan() => return ActivationOutcome::Active(me),
            Ok(me) if me.checkout_was_canceled() => return ActivationOutcome::Canceled(me),
            Ok(_) => {
                last_error_was_offline = false;
                backoff.on_successful_poll();
            }
            Err(AccountApiError::Unauthorized) => return ActivationOutcome::Revoked,
            Err(AccountApiError::Forbidden) => return ActivationOutcome::Denied,
            Err(error) if error.is_temporary() => {
                last_error_was_offline = true;
                backoff.on_offline_error();
            }
            Err(_) => {
                last_error_was_offline = false;
                backoff.on_server_error();
            }
        }

        let delay = backoff.delay();
        if tokio::time::Instant::now() + delay >= deadline {
            return ActivationOutcome::TimedOut {
                last_error_was_offline,
            };
        }
        tokio::time::sleep(delay).await;
    }
}

#[cfg(test)]
#[path = "subscription_api_tests.rs"]
mod tests;

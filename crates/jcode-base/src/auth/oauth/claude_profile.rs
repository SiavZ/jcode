// Purpose: Read the Claude OAuth profile and backfill saved account email and plan metadata.
// Invariants: Tolerate missing optional profile metadata, throttle background requests per home and label and never log profile error bodies.
// Outbound module/file tree:
// crates/jcode-base/src/auth/oauth/claude_profile.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/oauth.rs
// ├── crates/jcode-base/src/provider/anthropic.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/util.rs
// ├── external: anyhow [runtime]
// ├── external: futures [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/oauth/claude_profile.rs
// ├── crates/jcode-base/src/auth/oauth.rs
// ├── crates/jcode-base/src/auth/oauth_tests/basic.rs
// └── crates/jcode-base/src/auth/oauth_tests/flow/refresh.rs
use super::claude_auth;
use anyhow::Result;
use serde::Deserialize;
use std::time::Duration;

#[derive(Debug, Deserialize)]
pub(super) struct ClaudeProfileResponse {
    #[serde(default)]
    pub(super) account: ClaudeProfileAccount,
    // Optional metadata must not make an otherwise usable profile fail to parse.
    #[serde(default)]
    organization: serde_json::Value,
}

impl ClaudeProfileResponse {
    pub(super) fn subscription_type(&self) -> Option<String> {
        let explicit = self
            .organization
            .get("subscription_type")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned);
        if explicit.is_some() {
            return explicit;
        }
        // The live OAuth profile exposes organization_type rather than
        // subscription_type. Rate-limit tiers refine Max only when the
        // organization itself confirms that subscription family.
        match self
            .organization
            .get("organization_type")
            .and_then(serde_json::Value::as_str)?
        {
            "claude_max" => Some(
                match self
                    .organization
                    .get("rate_limit_tier")
                    .and_then(serde_json::Value::as_str)
                {
                    Some("default_claude_max_20x") => "max_20x",
                    Some("default_claude_max_5x") => "max_5x",
                    _ => "max",
                }
                .to_owned(),
            ),
            "claude_pro" => Some("pro".to_owned()),
            "claude_free" => Some("free".to_owned()),
            _ => None,
        }
    }
}

#[derive(Debug, Deserialize, Default)]
pub(super) struct ClaudeProfileAccount {
    pub(super) email: Option<String>,
}

pub(super) async fn fetch_claude_profile_at_url(
    access_token: &str,
    profile_url: &str,
) -> Result<ClaudeProfileResponse> {
    let client = crate::provider::shared_http_client();
    let resp = client
        .get(profile_url)
        .header("Accept", "application/json")
        .header(
            "User-Agent",
            crate::provider::anthropic::CLAUDE_CLI_USER_AGENT,
        )
        .header("anthropic-beta", "oauth-2025-04-20")
        .timeout(Duration::from_secs(super::CLAUDE_TOKEN_TIMEOUT_SECS))
        .bearer_auth(access_token)
        .send()
        .await?;

    if !resp.status().is_success() {
        let status = resp.status();
        let body = crate::util::http_error_body(resp, "HTTP error").await;
        anyhow::bail!("Profile fetch failed ({}): {}", status, body);
    }

    Ok(resp.json().await?)
}

/// Whose login a Claude token is, as far as its profile tells.
#[derive(Debug, Default)]
pub struct ClaudeLoginProfile {
    pub email: Option<String>,
    pub subscription_type: Option<String>,
}

/// Ask whose login a token is, without changing any saved credentials.
pub async fn fetch_claude_login_profile(access_token: &str) -> Result<ClaudeLoginProfile> {
    let profile = fetch_claude_profile_at_url(access_token, &super::claude_profile_url()).await?;
    Ok(ClaudeLoginProfile {
        subscription_type: profile.subscription_type(),
        email: profile
            .account
            .email
            .filter(|email| !email.trim().is_empty()),
    })
}

/// Save what the profile tells of a saved login. A refresh keeps its record, but
/// another login that took the label meanwhile gets nothing of it.
pub(super) async fn update_claude_account_profile(
    account: &claude_auth::AnthropicAccount,
) -> Result<()> {
    let profile = fetch_claude_login_profile(&account.access).await?;
    let _store_lock = crate::auth::account_store::lock_home_store("auth.json")?;
    let saved = claude_auth::list_accounts()?
        .into_iter()
        .find(|saved| saved.record_id == account.record_id);
    let Some(saved) = saved else {
        return Ok(());
    };
    claude_auth::update_account_profile_metadata(
        &saved.label,
        profile.email,
        profile.subscription_type,
    )
}

pub(super) const CLAUDE_PROFILE_PREFETCH_INTERVAL: Duration = Duration::from_secs(15 * 60);
pub(super) type ClaudeProfilePrefetchAttempts =
    std::collections::HashMap<(std::path::PathBuf, String), std::time::Instant>;

pub(super) fn reserve_claude_profile_prefetch(
    attempts: &mut ClaudeProfilePrefetchAttempts,
    home: &std::path::Path,
    label: &str,
    now: std::time::Instant,
) -> bool {
    attempts
        .retain(|_, attempted| now.duration_since(*attempted) < CLAUDE_PROFILE_PREFETCH_INTERVAL);
    match attempts.entry((home.to_path_buf(), label.to_owned())) {
        std::collections::hash_map::Entry::Occupied(_) => false,
        std::collections::hash_map::Entry::Vacant(entry) => {
            entry.insert(now);
            true
        }
    }
}

/// Opportunistically backfill unknown plans outside the render path. Failed or
/// incomplete profiles are also throttled, so new-session bursts cannot retry
/// every account repeatedly.
#[cfg(test)]
pub(crate) fn prefetch_missing_claude_subscription_metadata() {}

#[cfg(not(test))]
pub(crate) fn prefetch_missing_claude_subscription_metadata() {
    use futures::StreamExt;
    static ATTEMPTS: std::sync::OnceLock<std::sync::Mutex<ClaudeProfilePrefetchAttempts>> =
        std::sync::OnceLock::new();
    static REQUESTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);

    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        return;
    };
    let Ok(home) = crate::storage::jcode_dir() else {
        return;
    };
    let home = home.canonicalize().unwrap_or(home);
    let Ok(accounts) = claude_auth::list_accounts() else {
        return;
    };
    let Ok(mut attempts) = ATTEMPTS.get_or_init(Default::default).lock() else {
        return;
    };
    let now = std::time::Instant::now();
    let accounts: Vec<_> = accounts
        .into_iter()
        .filter(|account| {
            account
                .subscription_type
                .as_deref()
                .is_none_or(|plan| plan.trim().is_empty())
        })
        .filter(|account| !account.access.is_empty())
        .filter(|account| {
            reserve_claude_profile_prefetch(&mut attempts, &home, &account.label, now)
        })
        .collect();
    drop(attempts);
    if accounts.is_empty() {
        return;
    }
    runtime.spawn(async move {
        futures::stream::iter(accounts)
            .for_each_concurrent(2, |account| async move {
                let Ok(_permit) = REQUESTS.acquire().await else {
                    return;
                };
                // Never log a profile error body: it is untrusted and could
                // contain sensitive account information or reflected tokens.
                let _ = tokio::time::timeout(
                    Duration::from_secs(super::CLAUDE_TOKEN_TIMEOUT_SECS),
                    update_claude_account_profile(&account),
                )
                .await;
            })
            .await;
    });
}

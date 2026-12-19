// Purpose: Provide blocking quota checks, exhaustion lookups and throttled OpenAI revalidation.
// Invariants: Respect reset generations and return unknown when evidence is unavailable.
// Outbound module/file tree:
// crates/jcode-base/src/usage/account_probes.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-base/src/usage/accessors.rs
// ├── crates/jcode-base/src/usage/accounts.rs
// ├── crates/jcode-base/src/usage/anthropic_fetch.rs
// ├── crates/jcode-base/src/usage/cache.rs
// ├── crates/jcode-base/src/usage/credential_keys.rs
// ├── crates/jcode-base/src/usage/model.rs
// ├── crates/jcode-base/src/usage/provider_fetch.rs
// ├── crates/jcode-base/src/usage/snapshots.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/usage/account_probes.rs
// ├── crates/jcode-base/src/usage.rs
// └── crates/jcode-base/src/usage/cache_snapshot_tests.rs
use super::*;

/// Fetch usage data for a specific Anthropic account token (blocking).
/// Used for account rotation - checks if a particular account is exhausted.
/// Returns an error if the fetch fails (network, auth, etc.).
/// Results are cached per-account to avoid hammering the API.
pub fn fetch_usage_for_account_sync(
    access_token: &str,
    refresh_token: &str,
    expires_at: i64,
) -> Result<UsageData> {
    let cache_key = anthropic_usage_cache_key(access_token, None);

    if let Some(cached) = cached_or_shared_anthropic_usage(&cache_key) {
        return Ok(cached);
    }

    if tokio::runtime::Handle::try_current().is_err() {
        anyhow::bail!("Anthropic usage refresh requires a Tokio runtime")
    }

    let result = tokio::task::block_in_place(|| {
        tokio::runtime::Handle::current().block_on(fetch_usage_for_account(
            access_token.to_string(),
            refresh_token.to_string(),
            expires_at,
        ))
    });

    if let Ok(ref data) = result {
        store_anthropic_usage(cache_key, data.clone());
    }

    result
}

pub fn fetch_openai_usage_for_account_sync(
    label: &str,
    email: Option<String>,
    creds: auth::codex::CodexCredentials,
) -> Result<AccountUsageSnapshot> {
    let cache_key = openai_usage_cache_key(&creds.access_token, Some(label));
    if let Some(cached) = cached_openai_usage(&cache_key) {
        return Ok(openai_snapshot_from_usage(
            label.to_string(),
            email,
            &cached,
        ));
    }

    if tokio::runtime::Handle::try_current().is_err() {
        anyhow::bail!("OpenAI usage refresh requires a Tokio runtime")
    }

    let generation = openai_usage_generation();
    let report = tokio::task::block_in_place(|| {
        tokio::runtime::Handle::current().block_on(fetch_openai_usage_for_account(
            openai_provider_display_name(email.as_deref(), 2, false),
            creds,
            Some(label),
        ))
    });
    let data = openai_usage_data_from_provider_report(&report);
    anyhow::ensure!(
        generation == openai_usage_generation(),
        "OpenAI usage changed during a banked reset. Retry the usage check."
    );
    Ok(openai_snapshot_from_usage(label.to_string(), email, &data))
}

pub fn account_usage_probe_sync(provider: MultiAccountProviderKind) -> Option<AccountUsageProbe> {
    match provider {
        MultiAccountProviderKind::Anthropic => anthropic_account_usage_probe_sync(),
        MultiAccountProviderKind::OpenAI => openai_account_usage_probe_sync(),
    }
}

fn anthropic_account_usage_probe_sync() -> Option<AccountUsageProbe> {
    let Ok(accounts) = auth::claude::list_accounts() else {
        return None;
    };
    if accounts.is_empty() {
        return None;
    }

    let current_label = auth::claude::active_account_label()
        .or_else(|| accounts.first().map(|account| account.label.clone()))?;
    let active_cached = get_sync();

    let mut snapshots = Vec::with_capacity(accounts.len());
    for account in &accounts {
        let usage = if account.label == current_label && active_cached.fetched_at.is_some() {
            Ok(active_cached.clone())
        } else {
            fetch_usage_for_account_sync(&account.access, &account.refresh, account.expires)
        };

        match usage {
            Ok(usage) => snapshots.push(anthropic_snapshot_from_usage(
                account.label.clone(),
                account.email.clone(),
                &usage,
            )),
            Err(err) => snapshots.push(AccountUsageSnapshot {
                additional_windows: Vec::new(),
                label: account.label.clone(),
                email: account.email.clone(),
                exhausted: false,
                primary_label: None,
                five_hour_ratio: None,
                secondary_label: None,
                seven_day_ratio: None,
                five_hour_resets_at: None,
                seven_day_resets_at: None,
                resets_at: None,
                error: Some(err.to_string()),
            }),
        }
    }

    Some(AccountUsageProbe {
        provider: MultiAccountProviderKind::Anthropic,
        current_label,
        accounts: snapshots,
    })
}

fn openai_account_usage_probe_sync() -> Option<AccountUsageProbe> {
    let Ok(accounts) = auth::codex::list_accounts() else {
        return None;
    };
    if accounts.is_empty() {
        return None;
    }

    let current_label = auth::codex::active_account_label()
        .or_else(|| accounts.first().map(|account| account.label.clone()))?;
    let active_cached = get_openai_usage_sync();

    let mut snapshots = Vec::with_capacity(accounts.len());
    for account in &accounts {
        let usage = if account.label == current_label && active_cached.fetched_at.is_some() {
            Ok(openai_snapshot_from_usage(
                account.label.clone(),
                account.email.clone(),
                &active_cached,
            ))
        } else {
            fetch_openai_usage_for_account_sync(
                &account.label,
                account.email.clone(),
                auth::codex::CodexCredentials {
                    access_token: account.access_token.clone(),
                    refresh_token: account.refresh_token.clone(),
                    id_token: account.id_token.clone(),
                    account_id: account.account_id.clone(),
                    expires_at: account.expires_at,
                },
            )
        };

        match usage {
            Ok(snapshot) => snapshots.push(snapshot),
            Err(err) => snapshots.push(AccountUsageSnapshot {
                additional_windows: Vec::new(),
                label: account.label.clone(),
                email: account.email.clone(),
                exhausted: false,
                primary_label: None,
                five_hour_ratio: None,
                secondary_label: None,
                seven_day_ratio: None,
                five_hour_resets_at: None,
                seven_day_resets_at: None,
                resets_at: None,
                error: Some(err.to_string()),
            }),
        }
    }

    Some(AccountUsageProbe {
        provider: MultiAccountProviderKind::OpenAI,
        current_label,
        accounts: snapshots,
    })
}

async fn fetch_usage_for_account(
    access_token: String,
    _refresh_token: String,
    expires_at: i64,
) -> Result<UsageData> {
    let now_ms = chrono::Utc::now().timestamp_millis();
    if expires_at < now_ms {
        anyhow::bail!("OAuth token expired");
    }

    let cache_key = anthropic_usage_cache_key(&access_token, None);
    fetch_anthropic_usage_data(access_token, cache_key).await
}

/// Fetch the current Anthropic OAuth usage for an already-resolved access
/// token. This is used on the request path when model-scoped quota affects
/// routing. Unlike [`get`], it waits for the first fetch instead of returning
/// an empty snapshot while a background refresh starts.
pub async fn fetch_usage_for_access_token(access_token: &str) -> Result<UsageData> {
    let cache_key = anthropic_usage_cache_key(access_token, None);
    fetch_anthropic_usage_data(access_token.to_string(), cache_key).await
}

/// Minimum spacing between live rechecks of one marked-exhausted OpenAI label.
const OPENAI_EXHAUSTION_REVALIDATE_INTERVAL: Duration = Duration::from_secs(30);

static OPENAI_EXHAUSTION_REVALIDATED_AT: std::sync::LazyLock<
    std::sync::Mutex<HashMap<String, Instant>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(HashMap::new()));

/// Recheck a marked-exhausted OpenAI account against live usage before its
/// request is skipped. A usage-limit mark keeps the reset time the provider
/// reported, so an early reset (banked reset, plan change, a window that
/// rolled over sooner) was never noticed and every resume was skipped until
/// that time. When fresh usage confirms the account is open again, the cache
/// store hook clears the mark and cooldown. Throttled per label.
pub async fn revalidate_openai_account_exhaustion(label: &str) {
    let label = label.trim();
    if label.is_empty() {
        return;
    }
    {
        let mut checked = OPENAI_EXHAUSTION_REVALIDATED_AT
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if checked
            .get(label)
            .is_some_and(|at| at.elapsed() < OPENAI_EXHAUSTION_REVALIDATE_INTERVAL)
        {
            return;
        }
        checked.insert(label.to_string(), Instant::now());
    }
    let Ok(accounts) = auth::codex::list_accounts() else {
        return;
    };
    let Some(account) = accounts.into_iter().find(|account| account.label == label) else {
        return;
    };
    // Fake credentials may only reach an explicitly configured loopback test endpoint.
    if super::openai_usage_url().is_none() {
        return;
    }
    super::cache::forget_openai_usage_for_label(label);
    let fetch = super::provider_fetch::fetch_openai_usage_for_account(
        label.to_string(),
        auth::codex::CodexCredentials {
            access_token: account.access_token,
            refresh_token: account.refresh_token,
            id_token: account.id_token,
            account_id: account.account_id,
            expires_at: account.expires_at,
        },
        Some(label),
    );
    // Never hold a turn hostage to a slow usage endpoint.
    if tokio::time::timeout(Duration::from_secs(8), fetch)
        .await
        .is_err()
    {
        crate::logging::debug("OpenAI exhaustion recheck timed out");
    }
}

#[cfg(test)]
pub(crate) fn mark_openai_exhaustion_revalidated_for_tests(label: &str) {
    OPENAI_EXHAUSTION_REVALIDATED_AT
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert(label.to_string(), Instant::now());
}

#[cfg(test)]
pub(crate) fn reset_openai_exhaustion_revalidation_for_tests() {
    OPENAI_EXHAUSTION_REVALIDATED_AT
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clear();
}

/// Store an OpenAI label snapshot through the normal path, reset hook included.
#[cfg(test)]
pub(crate) fn store_openai_usage_for_label_for_tests(label: &str, data: OpenAIUsageData) {
    super::cache::store_openai_usage_for_generation(
        super::cache::openai_usage_generation(),
        super::cache::openai_usage_cache_key("", Some(label)),
        data,
    );
}

#[cfg(test)]
pub(crate) fn forget_openai_usage_for_label_for_tests(label: &str) {
    super::cache::forget_openai_usage_for_label(label);
}

/// Label-keyed usage view for per-session account failover. Returns
/// `Some(resets_at)` (unix seconds, when known) when the cached usage of this
/// account label says its windows are spent. Never fetches: cache only, so it
/// is safe on the request path.
pub fn account_label_usage_exhausted_sync(
    provider: MultiAccountProviderKind,
    label: &str,
) -> Option<Option<i64>> {
    let to_unix = |at: Option<&str>| {
        let Ok(reset) = chrono::DateTime::parse_from_rfc3339(at?) else {
            return None;
        };
        Some(reset.timestamp())
    };
    match provider {
        MultiAccountProviderKind::Anthropic => {
            let usage = cached_anthropic_usage_for_label(label)?;
            (usage.five_hour >= 0.99 && usage.seven_day >= 0.99).then(|| {
                to_unix(usage.five_hour_resets_at.as_deref())
                    .into_iter()
                    .chain(to_unix(usage.seven_day_resets_at.as_deref()))
                    .max()
            })
        }
        MultiAccountProviderKind::OpenAI => {
            let usage = cached_openai_usage_for_label(label)?;
            usage.exhausted().then(|| {
                [usage.five_hour.as_ref(), usage.seven_day.as_ref()]
                    .into_iter()
                    .flatten()
                    .filter_map(|window| to_unix(window.resets_at.as_deref()))
                    .max()
            })
        }
    }
}

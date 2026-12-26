// Purpose: Return active Claude and OpenAI snapshots and schedule background refreshes.
// Invariants: Bind Claude data to the current credential and avoid spawning without a runtime.
// Outbound module/file tree:
// crates/jcode-base/src/usage/accessors.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/claude_refresh_entrypoints.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-base/src/usage/active.rs
// ├── crates/jcode-base/src/usage/anthropic_fetch.rs
// ├── crates/jcode-base/src/usage/anthropic_response.rs
// ├── crates/jcode-base/src/usage/cache.rs
// ├── crates/jcode-base/src/usage/credential_keys.rs
// ├── crates/jcode-base/src/usage/flight.rs
// ├── crates/jcode-base/src/usage/model.rs
// ├── crates/jcode-base/src/usage/provider_fetch.rs
// ├── crates/jcode-base/src/usage/snapshots.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/usage/accessors.rs
// ├── crates/jcode-base/src/auth/claude_refresh_transaction_part_1_tests.rs
// ├── crates/jcode-base/src/auth/claude_standalone_usage_tests.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-base/src/usage/account_probes.rs
// ├── crates/jcode-base/src/usage/claude_refresh_source_tests.rs
// ├── crates/jcode-base/src/usage/credential_cache_tests.rs
// ├── crates/jcode-base/src/usage/local_activity/tests.rs
// ├── crates/jcode-base/src/usage/reports.rs
// ├── crates/jcode-base/src/usage/tasks.rs
// ├── crates/jcode-base/src/usage/tests.rs
// ├── crates/jcode-base/src/usage/tests/account_credentials.rs
// ├── crates/jcode-base/src/usage/tests/accounts.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_widget_usage.rs
// └── crates/jcode-tui/src/tui/app/window_account/failover.rs
use super::provider_fetch::fetch_openai_usage_report;
use super::*;

static REFRESH_IN_FLIGHT: AtomicBool = AtomicBool::new(false);

pub(super) fn current_anthropic_usage_key() -> Option<String> {
    let Ok(creds) = auth::claude::load_credentials() else {
        credential_keys::observe_selected_key(None);
        return None;
    };
    let key = anthropic_usage_cache_key(&creds.access_token, None);
    credential_keys::observe_selected_key(Some(&key));
    Some(key)
}

/// Quota prechecks must compare the snapshot with the login used now.
pub fn active_claude_usage_exhausted_sync() -> bool {
    let current = current_anthropic_usage_key();
    let Some(usage) = USAGE.get() else {
        return false;
    };
    let Ok(snapshot) = usage.try_read() else {
        return false;
    };
    if current.is_some() && snapshot.key == current {
        let data = snapshot.data.display_snapshot();
        return data.five_hour >= 0.99 && data.seven_day >= 0.99;
    }
    drop(snapshot);
    invalidate_active_anthropic_usage();
    try_spawn_refresh(usage.clone());
    false
}

/// Both success and failure retain the credential selected before the request.
async fn fetch_usage(
    creds: auth::claude::ClaudeCredentials,
    source: auth::claude::ClaudeRefreshSource,
    url: &str,
) -> (String, Result<UsageData>) {
    fetch_usage_with_credentials(
        creds,
        source,
        |token, source| async move {
            auth::oauth::refresh_claude_tokens_from_source(&token, &source).await
        },
        |access_token, key| async move {
            flight::fetch(key.clone(), || {
                fetch_anthropic_usage_data_uncached(access_token, key.clone(), url)
            })
            .await
        },
    )
    .await
}

pub(super) async fn fetch_usage_with_credentials<R, RF, P, PF>(
    creds: auth::claude::ClaudeCredentials,
    source: auth::claude::ClaudeRefreshSource,
    refresh: R,
    probe: P,
) -> (String, Result<UsageData>)
where
    R: FnOnce(String, auth::claude::ClaudeRefreshSource) -> RF,
    RF: std::future::Future<Output = Result<auth::oauth::OAuthTokens>>,
    P: FnOnce(String, String) -> PF,
    PF: std::future::Future<Output = Result<UsageData>>,
{
    let active_label = source.account_label().map(str::to_owned);
    let mut key = anthropic_usage_cache_key(&creds.access_token, active_label.as_deref());
    let result = async {
        if let Some(data) = cached_or_shared_anthropic_usage(&key) {
            return Ok(data);
        }
        let now = chrono::Utc::now().timestamp_millis();
        let access_token = if creds.expires_at < now + 300_000 && !creds.refresh_token.is_empty() {
            match refresh(creds.refresh_token, source).await {
                Ok(refreshed) => refreshed.access_token,
                Err(error) if creds.expires_at < now => {
                    return Err(anthropic_response::credential_error(error));
                }
                Err(_) => creds.access_token,
            }
        } else if creds.expires_at < now {
            return Err(anthropic_response::credential_error(anyhow::anyhow!(
                "OAuth token expired"
            )));
        } else {
            creds.access_token
        };
        key = anthropic_usage_cache_key(&access_token, active_label.as_deref());
        probe(access_token, key.clone()).await
    }
    .await;
    (key, result)
}

async fn refresh_usage(usage: Arc<RwLock<ActiveUsage>>, url: &str) {
    let (creds, source) = match auth::claude::load_credentials_with_source() {
        Ok(selected) => selected,
        Err(error) => {
            crate::logging::debug(&format!(
                "Cannot refresh Claude usage without credentials: {error}"
            ));
            return;
        }
    };
    let (key, result) = fetch_usage(creds, source, url).await;
    let mut snapshot = usage.write().await;
    let current = current_anthropic_usage_key();
    if current.as_deref() != Some(&key) {
        return;
    }
    match result {
        Ok(data) => {
            *snapshot = ActiveUsage {
                key: Some(key),
                data,
            }
        }
        Err(error) => {
            let message = error.to_string();
            if snapshot.key.as_deref() != Some(&key) {
                snapshot.data = UsageData::default();
            }
            let new_error = snapshot.data.last_error.as_deref() != Some(&message);
            snapshot.key = Some(key);
            snapshot.data.last_error = Some(message.clone());
            snapshot.data.fetched_at = Some(Instant::now());
            if new_error {
                crate::logging::error(&format!("Usage fetch error: {message}"));
            }
        }
    }
}

struct RefreshFinished;
impl Drop for RefreshFinished {
    fn drop(&mut self) {
        REFRESH_IN_FLIGHT.store(false, Ordering::SeqCst);
    }
}
fn try_spawn_refresh(usage: Arc<RwLock<ActiveUsage>>) {
    // A test's lookup would outlive its lock and refill the login index while
    // the next test uses it. Tests that need a lookup await it themselves.
    if cfg!(test) {
        return;
    }
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        return;
    };
    if REFRESH_IN_FLIGHT
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return;
    }
    // Capture before spawning so dropping an unpolled task releases admission too.
    let finished = RefreshFinished;
    runtime.spawn(async move {
        let _finished = finished;
        refresh_usage(usage, USAGE_URL).await;
    });
}

/// Get current usage data, refreshing if stale.
pub async fn get() -> UsageData {
    let usage = get_usage().await;
    let snapshot = usage.read().await;
    let current = snapshot
        .key
        .as_deref()
        .is_some_and(credential_keys::key_is_current);
    if !current || snapshot.data.is_stale() {
        try_spawn_refresh(usage.clone());
    }
    if current {
        snapshot.data.display_snapshot()
    } else {
        UsageData::default()
    }
}

static OPENAI_REFRESH_IN_FLIGHT: AtomicBool = AtomicBool::new(false);

async fn fetch_openai_usage_data() -> OpenAIUsageData {
    match fetch_openai_usage_report().await {
        Some(report) => openai_usage_data_from_provider_report(&report),
        None => OpenAIUsageData {
            fetched_at: Some(Instant::now()),
            last_error: Some("No OpenAI/Codex OAuth credentials found".to_string()),
            ..Default::default()
        },
    }
}

async fn refresh_openai_usage(usage: Arc<RwLock<OpenAIUsageData>>) {
    let generation = openai_usage_generation();
    let new_data = fetch_openai_usage_data().await;
    let mut cached = usage.write().await;
    if generation == openai_usage_generation() {
        *cached = new_data;
    }
}

fn try_spawn_openai_refresh(usage: Arc<RwLock<OpenAIUsageData>>) {
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        return;
    };
    if OPENAI_REFRESH_IN_FLIGHT
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return;
    }

    runtime.spawn(async move {
        refresh_openai_usage(usage).await;
        OPENAI_REFRESH_IN_FLIGHT.store(false, Ordering::SeqCst);
    });
}

pub async fn get_openai_usage() -> OpenAIUsageData {
    let usage = get_openai_usage_cell().await;

    let (should_refresh, current_data) = {
        let data = usage.read().await;
        (data.is_stale(), data.clone())
    };

    if should_refresh {
        try_spawn_openai_refresh(usage.clone());
    }

    current_data.display_snapshot()
}

pub fn get_openai_usage_sync() -> OpenAIUsageData {
    if let Some(usage) = OPENAI_USAGE.get()
        && let Ok(data) = usage.try_read()
    {
        if data.is_stale() {
            try_spawn_openai_refresh(usage.clone());
        }
        return data.display_snapshot();
    }

    if tokio::runtime::Handle::try_current().is_ok() {
        tokio::spawn(async {
            let _ = get_openai_usage().await;
        });
    }

    OpenAIUsageData::default()
}

/// Check if extra usage (1M context, etc.) is enabled for the account.
/// Returns false if unknown/not yet fetched.
pub fn has_extra_usage() -> bool {
    if let Some(usage) = USAGE.get()
        && let Ok(data) = usage.try_read()
    {
        return data
            .key
            .as_deref()
            .is_some_and(credential_keys::key_is_current)
            && data.data.extra_usage_enabled;
    }
    false
}

/// Get usage data synchronously (returns cached data, triggers refresh if stale)
pub fn get_sync() -> UsageData {
    if let Some(usage) = USAGE.get()
        && let Ok(snapshot) = usage.try_read()
    {
        let current = snapshot
            .key
            .as_deref()
            .is_some_and(credential_keys::key_is_current);
        if !current || snapshot.data.is_stale() {
            try_spawn_refresh(usage.clone());
        }
        return if current {
            snapshot.data.display_snapshot()
        } else {
            UsageData::default()
        };
    }
    if let Ok(runtime) = tokio::runtime::Handle::try_current() {
        runtime.spawn(async {
            let _ = get().await;
        });
    }
    UsageData::default()
}

#[cfg(test)]
pub(super) async fn set_active_usage_for_tests(data: UsageData, key: Option<String>) {
    credential_keys::observe_selected_key(key.as_deref());
    *get_usage().await.write().await = ActiveUsage { key, data };
}
#[cfg(test)]
pub(super) fn set_active_usage_key(key: Option<String>) {
    if let Some(usage) = USAGE.get()
        && let Ok(mut snapshot) = usage.try_write()
    {
        snapshot.key = key;
    }
}

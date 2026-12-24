// Purpose: Read account exhaustion and publish or invalidate per-credential quota samples.
// Invariants: Reject pre-reset OpenAI results and release cache locks before clearing availability marks.
// Outbound module/file tree:
// crates/jcode-base/src/usage/cache.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/model_provider_availability.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-base/src/usage/accounts.rs
// ├── crates/jcode-base/src/usage/active.rs
// ├── crates/jcode-base/src/usage/cache/account_snapshot_tests.rs
// ├── crates/jcode-base/src/usage/cache_snapshot_tests.rs
// ├── crates/jcode-base/src/usage/credential_keys.rs
// ├── crates/jcode-base/src/usage/disk_cache.rs
// ├── crates/jcode-base/src/usage/disk_cache/transfer.rs
// ├── crates/jcode-base/src/usage/display.rs
// ├── crates/jcode-base/src/usage/model.rs
// ├── crates/jcode-base/src/usage/openai_helpers.rs
// ├── crates/jcode-base/src/usage/remote_accounts.rs
// ├── crates/jcode-base/src/usage/snapshots.rs
// ├── external: chrono [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/usage/cache.rs
// ├── crates/jcode-app-core/src/ambient/scheduler.rs
// ├── crates/jcode-base/src/auth/claude_grant_store_tests.rs
// ├── crates/jcode-base/src/auth/claude_refresh_transaction_part_1_tests.rs
// ├── crates/jcode-base/src/auth/claude_refresh_transaction_tests/aliases.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-base/src/usage/accessors.rs
// ├── crates/jcode-base/src/usage/account_fetch.rs
// ├── crates/jcode-base/src/usage/account_probes.rs
// ├── crates/jcode-base/src/usage/anthropic_fetch.rs
// ├── crates/jcode-base/src/usage/anthropic_reset.rs
// ├── crates/jcode-base/src/usage/anthropic_response.rs
// ├── crates/jcode-base/src/usage/cache/account_snapshot_tests.rs
// ├── crates/jcode-base/src/usage/cache_snapshot_tests.rs
// ├── crates/jcode-base/src/usage/credential_cache_tests.rs
// ├── crates/jcode-base/src/usage/credential_keys.rs
// ├── crates/jcode-base/src/usage/flight.rs
// ├── crates/jcode-base/src/usage/flight_tests.rs
// ├── crates/jcode-base/src/usage/openai_reset.rs
// ├── crates/jcode-base/src/usage/openai_reset/tests.rs
// ├── crates/jcode-base/src/usage/provider_fetch.rs
// ├── crates/jcode-base/src/usage/reports.rs
// ├── crates/jcode-base/src/usage/saved_accounts.rs
// ├── crates/jcode-base/src/usage/subscription_cases_1_tests.rs
// ├── crates/jcode-base/src/usage/tests/account_credentials.rs
// ├── crates/jcode-base/src/usage/tests/accounts.rs
// └── crates/jcode-tui/src/tui/app/tui_state_widget_usage.rs
use super::active::{ANTHROPIC_USAGE_CACHE, OPENAI_ACCOUNT_USAGE_CACHE};
pub(super) use super::active::{anthropic_usage_cache, openai_usage_cache};
#[cfg(test)]
use super::openai_helpers::classify_openai_limits;
use super::snapshots::*;
use super::{AccountUsageSnapshot, OpenAIUsageData, UsageData};
use std::collections::HashMap;
#[cfg(test)]
use std::time::Instant;

pub use super::credential_keys::carry_anthropic_usage_across_token_refresh;
pub(crate) use super::credential_keys::{
    anthropic_usage_cache_key, update_anthropic_usage_credentials,
};

static OPENAI_USAGE_GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub(crate) fn openai_usage_generation() -> u64 {
    OPENAI_USAGE_GENERATION.load(std::sync::atomic::Ordering::SeqCst)
}

/// Called while holding the lock that publishes an OpenAI unavailability mark.
/// Its version lets a deferred snapshot clear only observations it includes.
pub(crate) fn note_openai_unavailability_observed() -> u64 {
    OPENAI_USAGE_GENERATION.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1
}

/// Prime cold-start account routing with known exhausted quotas from the
/// authoritative per-account usage cache, not the advisory UI startup snapshot. Call only during provider
/// initialization, never from a quota accessor or renderer. Live process state
/// wins over disk, including newer probes and explicit quota resets.
pub(crate) fn hydrate_persisted_account_usage() {
    let persisted = super::disk_cache::saved_account_last_good();
    if persisted.is_empty() {
        return;
    }
    if let Ok(mut cache) = anthropic_usage_cache().lock() {
        for (key, usage) in persisted {
            if anthropic_known_exhausted(&usage) {
                cache.entry(key).or_insert(usage);
            }
        }
    }
}

/// Read fresh usage attributed to a saved account without probing credentials,
/// reading files, waiting for a cache lock, or scheduling a network refresh.
/// Missing, stale, and failed reports are unknown, not zero usage.
pub fn cached_account_usage_snapshot(
    provider: super::MultiAccountProviderKind,
    label: &str,
) -> Option<AccountUsageSnapshot> {
    cached_account_usage_status_snapshot(provider, label).filter(|usage| usage.error.is_none())
}

/// Read fresh account-scoped usage, including failed probes for status indicators.
/// A failed probe must not be interpreted as zero usage or an exhausted quota.
/// Like the quota-only accessor, this never probes or blocks the render thread.
pub fn cached_account_usage_status_snapshot(
    provider: super::MultiAccountProviderKind,
    label: &str,
) -> Option<AccountUsageSnapshot> {
    if let Some(remote) = super::remote_accounts::cached(provider, label) {
        return remote;
    }
    let label = label.trim();
    if label.is_empty() {
        return None;
    }
    let key = format!("label:{label}");
    match provider {
        super::MultiAccountProviderKind::Anthropic => {
            let map = ANTHROPIC_USAGE_CACHE.get()?.try_lock().ok()?;
            let data = anthropic_usage_for_label(&map, label)?;
            if data.is_stale() {
                return None;
            }
            Some(anthropic_snapshot_from_usage(label.into(), None, data))
        }
        super::MultiAccountProviderKind::OpenAI => {
            let map = OPENAI_ACCOUNT_USAGE_CACHE.get()?.try_lock().ok()?;
            let data = map.get(&key)?;
            if data.is_stale() {
                return None;
            }
            Some(openai_snapshot_from_usage(label.into(), None, data))
        }
    }
}

/// Whether a saved account is known to be out of quota right now. Unlike
/// `cached_account_usage_snapshot`, an old sample still counts while the
/// exhausted window's reset time is in the future: a weekly limit observed an
/// hour ago is still binding, and routing a new session or a failover onto it
/// only wastes a request. Unknown usage is never treated as exhausted.
/// Never probes, reads credentials, or blocks on a contended cache lock.
pub fn account_known_exhausted(provider: super::MultiAccountProviderKind, label: &str) -> bool {
    if let Some(remote) = super::remote_accounts::cached(provider, label) {
        return remote.is_some_and(|snapshot| {
            snapshot.exhausted
                || (provider == super::MultiAccountProviderKind::Anthropic
                    && [snapshot.five_hour_ratio, snapshot.seven_day_ratio]
                        .into_iter()
                        .flatten()
                        .any(|ratio| ratio >= 0.99)
                    && reset_in_future(snapshot.resets_at.as_deref()))
        });
    }
    let label = label.trim();
    if label.is_empty() {
        return false;
    }
    let key = format!("label:{label}");
    match provider {
        super::MultiAccountProviderKind::Anthropic => ANTHROPIC_USAGE_CACHE
            .get()
            .and_then(|cache| cache.try_lock().ok())
            .and_then(|map| anthropic_usage_for_label(&map, label).map(anthropic_known_exhausted))
            .unwrap_or(false),
        super::MultiAccountProviderKind::OpenAI => OPENAI_ACCOUNT_USAGE_CACHE
            .get()
            .and_then(|cache| cache.try_lock().ok())
            .and_then(|map| map.get(&key).map(openai_known_exhausted))
            .unwrap_or(false),
    }
}

/// Only on the request path: before refusing a cached Claude account, check
/// whether another process (e.g. Desktop polling) already observed recovery.
/// Never probe the network or hold the cache lock across disk I/O.
pub(crate) fn request_account_exhausted(
    provider: super::MultiAccountProviderKind,
    label: &str,
) -> bool {
    if !account_known_exhausted(provider, label) {
        return false;
    }
    if provider != super::MultiAccountProviderKind::Anthropic
        || super::remote_accounts::cached(provider, label).is_some()
    {
        return true;
    }
    // Claude usage is keyed by credential, not label (see anthropic_usage_for_label).
    let Some(key) = super::credential_keys::current_key_for_label(label.trim()) else {
        return true;
    };
    if let Some(shared) = super::disk_cache::fresh(&key)
        && shared.last_error.is_none()
        && let Ok(mut cache) = anthropic_usage_cache().lock()
        && let Some(current) = cache.get_mut(&key)
        && shared.last_success_at > current.last_success_at
    {
        *current = shared;
        return anthropic_known_exhausted(current);
    }
    true
}

fn reset_in_future(reset: Option<&str>) -> bool {
    reset
        .and_then(|reset| chrono::DateTime::parse_from_rfc3339(reset).ok())
        .is_some_and(|reset| reset > chrono::Utc::now())
}

fn anthropic_known_exhausted(data: &UsageData) -> bool {
    // The snapshot already discards rolled-over windows and failed probes
    // without a real last-good sample.
    let snapshot = anthropic_snapshot_from_usage(String::new(), None, data);
    let dated = |ratio: Option<f32>, reset: Option<&str>| {
        ratio.is_some_and(|ratio| ratio >= 0.99) && reset_in_future(reset)
    };
    dated(
        snapshot.five_hour_ratio,
        data.five_hour_resets_at.as_deref(),
    ) || dated(
        snapshot.seven_day_ratio,
        data.seven_day_resets_at.as_deref(),
    ) || (!data.is_stale() && snapshot.exhausted)
}

fn openai_known_exhausted(data: &OpenAIUsageData) -> bool {
    if !data.is_stale() && data.last_error.is_none() && data.exhausted() {
        return true;
    }
    // OpenAI can round to 100% while still serving, so a stale sample only
    // counts when the provider also enforced the limit.
    data.hard_limit_reached
        && [data.five_hour.as_ref(), data.seven_day.as_ref()]
            .into_iter()
            .flatten()
            .any(|window| {
                window.usage_ratio >= 0.99 && reset_in_future(window.resets_at.as_deref())
            })
}

#[cfg(test)]
mod account_snapshot_tests;

pub(super) fn invalidate_openai_usage_after_reset(access_token: &str, account_label: Option<&str>) {
    if let Ok(mut map) = openai_usage_cache().lock() {
        OPENAI_USAGE_GENERATION.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if account_label.is_none() && access_token.is_empty() {
            // A daemon cannot receive the TUI's bearer token over the protocol.
            // Legacy/external OAuth caches have token keys, not account labels.
            map.retain(|key, _| !key.starts_with("token:"));
        } else {
            map.remove(&openai_usage_cache_key(access_token, account_label));
            map.remove(&openai_usage_cache_key(access_token, None));
        }
    }
    if let Ok(mut cache) = super::PROVIDER_USAGE_CACHE.lock() {
        // Removing just OpenAI can leave an all-fresh map of other providers,
        // causing fetch_all_provider_usage to skip fetching OpenAI entirely.
        // Their per-account caches remain intact, so clearing this aggregate is cheap.
        *cache = None;
    }
}

/// Forget one Claude login's quota after a session-limit reset so the next
/// check fetches fresh limits. `None` clears token-keyed (unlabelled) entries.
pub(super) fn invalidate_anthropic_usage_after_reset(account_label: Option<&str>) {
    let key = account_label.and_then(super::credential_keys::current_key_for_label);
    let matches = |candidate: &str| match &key {
        Some(key) => candidate == key,
        None if account_label.is_none() => candidate.starts_with("token:"),
        None => false,
    };
    if let Ok(mut map) = anthropic_usage_cache().lock() {
        map.retain(|candidate, _| !matches(candidate));
    }
    super::disk_cache::invalidate(matches);
    super::active::invalidate_active_anthropic_usage();
    if let Ok(mut cache) = super::PROVIDER_USAGE_CACHE.lock() {
        // As for OpenAI: a partially cleared aggregate would skip the refetch.
        *cache = None;
    }
}

#[cfg(test)]
fn anthropic_usage_cache_key_with_accounts<'a>(
    access_token: &str,
    account_label: Option<&str>,
    _accounts: impl Iterator<Item = (&'a str, &'a str)>,
) -> String {
    anthropic_usage_cache_key(access_token, account_label)
}

pub(super) fn openai_usage_cache_key(access_token: &str, account_label: Option<&str>) -> String {
    if let Some(label) = account_label
        .map(str::trim)
        .filter(|label| !label.is_empty())
    {
        return format!("label:{}", label);
    }

    let prefix = access_token
        .get(..20)
        .unwrap_or(access_token)
        .trim()
        .to_string();
    format!("token:{}", prefix)
}

pub(super) fn cached_anthropic_usage(cache_key: &str) -> Option<UsageData> {
    let cache = anthropic_usage_cache();
    let map = cache.lock().ok()?;
    let cached = map.get(cache_key)?.clone();
    (!cached.is_stale()).then_some(cached)
}

fn anthropic_usage_for_label<'a>(
    map: &'a HashMap<String, UsageData>,
    label: &str,
) -> Option<&'a UsageData> {
    map.get(&super::credential_keys::current_key_for_label(label)?)
}

/// Fresh cached usage for the credential currently saved under a Claude label.
pub(super) fn cached_anthropic_usage_for_label(label: &str) -> Option<UsageData> {
    let map = anthropic_usage_cache().lock().ok()?;
    anthropic_usage_for_label(&map, label)
        .filter(|data| !data.is_stale())
        .cloned()
}

/// Fresh cached usage for an OpenAI account label.
pub(super) fn cached_openai_usage_for_label(label: &str) -> Option<OpenAIUsageData> {
    cached_openai_usage(&openai_usage_cache_key("", Some(label)))
}

/// Forget one OpenAI label's cached usage so the next read refetches it.
pub(super) fn forget_openai_usage_for_label(label: &str) {
    if let Ok(mut map) = openai_usage_cache().lock() {
        map.remove(&openai_usage_cache_key("", Some(label)));
    }
}

/// Credential refresh callers must respect the shared backoff too, before
/// attempting any network operation with an expired credential.
pub(super) fn cached_or_shared_anthropic_usage(cache_key: &str) -> Option<UsageData> {
    let cached = cached_anthropic_usage(cache_key);
    if let Some(error) = cached.as_ref().and_then(|data| data.last_error.as_deref()) {
        // Another process may have observed fresh model-response quotas or
        // repaired the login while this daemon still holds an old failure.
        if let Some(data) = super::disk_cache::fresh(cache_key) {
            store_anthropic_usage(cache_key.to_string(), data.clone());
            return Some(data);
        }
        // Only a removed auth failure signifies a relogin. A missing file
        // must not cancel the RAM copy of a provider's throttle deadline.
        if super::disk_cache::is_auth_failure(error) {
            if let Ok(mut cache) = anthropic_usage_cache().lock() {
                cache.remove(cache_key);
            }
            return None;
        }
        return cached;
    }
    cached.or_else(|| {
        let data = super::disk_cache::fresh(cache_key)?;
        store_anthropic_usage(cache_key.to_string(), data.clone());
        Some(data)
    })
}

pub(super) fn store_anthropic_usage(cache_key: String, data: UsageData) {
    if let Ok(mut map) = anthropic_usage_cache().lock() {
        map.insert(cache_key, data);
    }
}

pub(super) fn cached_openai_usage(cache_key: &str) -> Option<OpenAIUsageData> {
    let cache = openai_usage_cache();
    let map = cache.lock().ok()?;
    let cached = map.get(cache_key)?.clone();
    (!cached.is_stale()).then_some(cached)
}

/// A recent successful snapshot that may stand in for a failed transport
/// probe. Rolled-over windows and old data are never reused.
pub(super) fn recent_good_openai_usage(cache_key: &str) -> Option<OpenAIUsageData> {
    let cache = openai_usage_cache();
    let map = cache.lock().ok()?;
    let cached = map.get(cache_key)?;
    let recent = cached
        .fetched_at
        .is_some_and(|at| at.elapsed() <= super::TRANSPORT_LAST_GOOD_MAX_AGE);
    let rolled_over = super::display::usage_reset_passed([
        cached
            .five_hour
            .as_ref()
            .and_then(|w| w.resets_at.as_deref()),
        cached
            .seven_day
            .as_ref()
            .and_then(|w| w.resets_at.as_deref()),
        cached.spark.as_ref().and_then(|w| w.resets_at.as_deref()),
    ]);
    (recent && !rolled_over && cached.last_error.is_none() && cached.has_limits())
        .then(|| cached.clone())
}

#[cfg(test)]
pub(super) fn store_openai_usage(cache_key: String, data: OpenAIUsageData) {
    store_openai_usage_for_generation(openai_usage_generation(), cache_key, data);
}

pub(super) fn store_openai_usage_for_generation(
    generation: u64,
    cache_key: String,
    data: OpenAIUsageData,
) {
    store_openai_usage_for_generation_then(generation, cache_key, data, || {});
}

pub(crate) fn store_openai_usage_for_generation_then(
    generation: u64,
    cache_key: String,
    data: OpenAIUsageData,
    before_clear: impl FnOnce(),
) {
    // Some(None) identifies an accepted token-key snapshot for the literal
    // default scope. None means no confirmed scope should be cleared.
    // Clear after the cache lock is released to keep lock order flat.
    let mut reset_scope: Option<Option<String>> = None;
    if let Ok(mut map) = openai_usage_cache().lock() {
        // A request begun before a reset must not reinstate the old exhausted quota.
        if generation != openai_usage_generation() {
            return;
        }
        if data.confirms_usage_available() {
            if let Some(label) = cache_key.strip_prefix("label:") {
                reset_scope = Some(Some(label.to_string()));
            } else if cache_key.starts_with("token:") {
                reset_scope = Some(None);
            }
        }
        let previous = map.get(&cache_key).cloned();
        let previous_exhausted = previous
            .as_ref()
            .map(OpenAIUsageData::exhausted)
            .unwrap_or(false);
        let current_exhausted = data.exhausted();
        let previous_hard_limit = previous
            .as_ref()
            .map(|usage| usage.hard_limit_reached)
            .unwrap_or(false);
        if previous.is_none()
            || previous_exhausted != current_exhausted
            || previous_hard_limit != data.hard_limit_reached
        {
            crate::logging::info(&format!(
                "OpenAI limit diag: usage cache update key={} prev_exhausted={} new_exhausted={} prev_hard_limit={} new_hard_limit={} snapshot=({})",
                cache_key,
                previous_exhausted,
                current_exhausted,
                previous_hard_limit,
                data.hard_limit_reached,
                data.diagnostic_fields()
            ));
        }
        map.insert(cache_key, data);
    }
    if let Some(scope) = reset_scope {
        before_clear();
        // Fresh usage says this exact scope is open again (an early or banked
        // reset, or the window rolled over). Only named scopes have a ledger.
        crate::provider::models::clear_openai_unavailability_through_generation(
            scope.as_deref(),
            generation,
        );
    }
}

#[cfg(test)]
#[path = "cache_snapshot_tests.rs"]
mod stale_account_snapshot_tests;

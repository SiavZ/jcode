// Purpose: Coordinate Claude quota probes and persist last-good samples and adaptive deadlines.
// Invariants: Lock separate inodes during updates and preserve throttle deadlines through refresh or invalidation.
// Outbound module/file tree:
// crates/jcode-base/src/usage/disk_cache.rs
// ├── crates/jcode-base/src/auth/refresh_state.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-base/src/usage/disk_cache/locks.rs
// ├── crates/jcode-base/src/usage/disk_cache/tests.rs
// ├── crates/jcode-base/src/usage/disk_cache/transfer.rs
// ├── crates/jcode-base/src/usage/model.rs
// ├── external: chrono [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/usage/disk_cache.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-base/src/usage/account_fetch.rs
// ├── crates/jcode-base/src/usage/anthropic_fetch.rs
// ├── crates/jcode-base/src/usage/anthropic_reset.rs
// ├── crates/jcode-base/src/usage/anthropic_response.rs
// ├── crates/jcode-base/src/usage/cache.rs
// ├── crates/jcode-base/src/usage/cache/account_snapshot_tests.rs
// ├── crates/jcode-base/src/usage/credential_keys.rs
// ├── crates/jcode-base/src/usage/disk_cache/tests.rs
// ├── crates/jcode-base/src/usage/disk_cache/tests/deadlines.rs
// ├── crates/jcode-base/src/usage/disk_cache/transfer.rs
// ├── crates/jcode-base/src/usage/flight.rs
// ├── crates/jcode-base/src/usage/flight_tests.rs
// ├── crates/jcode-base/src/usage/openai_reset/automatic.rs
// └── crates/jcode-base/src/usage/tests/account_credentials.rs
//! Cross-process Anthropic OAuth usage cache.
//!
//! `jcode usage --json` runs as a fresh process on every poll (Jcode Desktop
//! polls once a minute), so the in-memory cache alone never absorbs repeat
//! requests and Anthropic's usage endpoint answers 429. Persisting the last
//! response and any error backoff lets every process share one fetch cadence,
//! and keeps the last good limits visible while the endpoint is throttled.

use super::{
    ANTHROPIC_CACHE_DURATION, ERROR_BACKOFF, ModelScopedUsageWindow, RATE_LIMIT_BACKOFF, UsageData,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

mod locks;
pub(super) use locks::lock_probe;
use locks::map_lock;

/// Last good limits stay useful while the endpoint is throttled. Rolled-over
/// windows are zeroed by `display_snapshot`, so older data is never shown as
/// current usage past its reset time.
const LAST_GOOD_MAX_AGE: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
struct Snapshot {
    fetched_unix_ms: i64,
    five_hour: f32,
    five_hour_resets_at: Option<String>,
    seven_day: f32,
    seven_day_resets_at: Option<String>,
    seven_day_opus: Option<f32>,
    #[serde(default)]
    model_scoped: Vec<(String, f32, Option<String>)>,
    extra_usage_enabled: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
struct Entry {
    /// Reset metadata from the same coordinated usage response. Contains no credentials.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reset_status: Option<serde_json::Value>,
    last_good: Option<Snapshot>,
    /// Latest failure and when it happened, for cross-process backoff.
    error: Option<String>,
    error_unix_ms: Option<i64>,
    /// Learned per-account polling interval survives successful retries.
    #[serde(default)]
    adaptive_interval_secs: u64,
    #[serde(default)]
    retry_not_before_ms: Option<i64>,
}

fn path() -> Option<PathBuf> {
    Some(
        crate::storage::jcode_dir()
            .ok()?
            .join("anthropic_usage_cache.json"),
    )
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn age(unix_ms: i64) -> Duration {
    Duration::from_millis(now_ms().saturating_sub(unix_ms).max(0) as u64)
}

fn instant_for(unix_ms: i64) -> Instant {
    let now = Instant::now();
    now.checked_sub(age(unix_ms)).unwrap_or(now)
}

fn load() -> HashMap<String, Entry> {
    path()
        .and_then(|path| std::fs::read(path).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn update(key: &str, change: impl FnOnce(&mut Entry)) -> Entry {
    let Some(path) = path() else {
        let mut entry = Entry::default();
        change(&mut entry);
        return entry;
    };
    let Ok(_lock) = map_lock(&path) else {
        let mut entry = Entry::default();
        change(&mut entry);
        return entry;
    };
    let mut map = load();
    let entry = map.entry(key.to_string()).or_default();
    change(entry);
    let result = entry.clone();
    // Drop logins whose only data is long expired.
    map.retain(|_, entry| {
        entry.adaptive_interval_secs > 0
            || entry.retry_not_before_ms.is_some_and(|at| at > now_ms())
            || entry
                .last_good
                .as_ref()
                .is_some_and(|good| age(good.fetched_unix_ms) < LAST_GOOD_MAX_AGE)
            || entry
                .error_unix_ms
                .is_some_and(|at| age(at) < RATE_LIMIT_BACKOFF)
    });
    let _ = crate::storage::write_json_secret(&path, &map);
    result
}

fn is_rate_limit(error: &str) -> bool {
    error.contains("429") || error.contains("rate limit") || error.contains("Rate limited")
}

fn to_usage(snapshot: &Snapshot, last_error: Option<String>) -> UsageData {
    UsageData {
        five_hour: snapshot.five_hour,
        five_hour_resets_at: snapshot.five_hour_resets_at.clone(),
        seven_day: snapshot.seven_day,
        seven_day_resets_at: snapshot.seven_day_resets_at.clone(),
        seven_day_opus: snapshot.seven_day_opus,
        model_scoped: snapshot
            .model_scoped
            .iter()
            .map(
                |(model_name, utilization, resets_at)| ModelScopedUsageWindow {
                    model_name: model_name.clone(),
                    utilization: *utilization,
                    resets_at: resets_at.clone(),
                },
            )
            .collect(),
        extra_usage_enabled: snapshot.extra_usage_enabled,
        fetched_at: Some(instant_for(snapshot.fetched_unix_ms)),
        last_success_at: Some(instant_for(snapshot.fetched_unix_ms)),
        refresh_after: None,
        last_error,
    }
}

/// Data another process fetched recently enough to reuse without a request.
/// A recent failure returns the last good limits when there are any, else
/// the error itself, so throttled logins keep backing off across processes.
fn interval(entry: &Entry) -> Duration {
    Duration::from_secs(
        entry
            .adaptive_interval_secs
            .clamp(ANTHROPIC_CACHE_DURATION.as_secs(), 3600),
    )
}

fn deadline(entry: &Entry) -> Option<i64> {
    let success = entry.last_good.as_ref().map(|good| {
        good.fetched_unix_ms
            .saturating_add(interval(entry).as_millis() as i64)
    });
    let failure = entry
        .error
        .as_ref()
        .zip(entry.error_unix_ms)
        .map(|(error, at)| {
            let delay = if is_rate_limit(error) {
                interval(entry).max(RATE_LIMIT_BACKOFF)
            } else {
                ERROR_BACKOFF
            };
            at.saturating_add(delay.as_millis() as i64)
        });
    success
        .into_iter()
        .chain(failure)
        .chain(entry.retry_not_before_ms)
        .max()
}

fn entry_usage(entry: &Entry) -> UsageData {
    let mut usage =
        entry
            .last_good
            .as_ref()
            .filter(|good| age(good.fetched_unix_ms) < LAST_GOOD_MAX_AGE)
            .map(|good| to_usage(good, entry.error.clone()))
            .unwrap_or_else(|| UsageData {
                last_error: Some(entry.error.clone().unwrap_or_else(|| {
                    "Usage limits unavailable until next scheduled probe".into()
                })),
                ..Default::default()
            });
    if let Some(at) = entry.error_unix_ms {
        usage.fetched_at = Some(instant_for(at));
    }
    if let Some(at) = deadline(entry) {
        usage.refresh_after = Instant::now().checked_add(Duration::from_millis(
            at.saturating_sub(now_ms()).max(0) as u64,
        ));
    }
    usage
}

pub(super) fn reset_status(key: &str) -> Option<serde_json::Value> {
    let entry = load().remove(key)?;
    if entry.error.is_some() || deadline(&entry)? <= now_ms() {
        return None;
    }
    entry.last_good.as_ref()?;
    entry.reset_status
}

pub(super) fn fresh(key: &str) -> Option<UsageData> {
    let entry = load().remove(key)?;
    (deadline(&entry)? > now_ms()).then(|| entry_usage(&entry))
}

mod transfer;
pub(super) use transfer::saved_account_last_good;
pub use transfer::{export_last_good, import_last_good};

/// Last good limits for a failed request, if any are recent enough to show.
#[cfg(test)]
pub(super) fn last_good(key: &str) -> Option<UsageData> {
    let good = load().remove(key)?.last_good?;
    (age(good.fetched_unix_ms) < LAST_GOOD_MAX_AGE).then(|| to_usage(&good, None))
}

#[cfg(test)]
pub(super) fn store_success(key: &str, data: &UsageData) -> UsageData {
    store_success_with_reset_status(key, data, None)
}

/// Model responses carry quota telemetry independently of the usage endpoint.
/// Refresh the two observed windows without treating old model-scoped quotas
/// as newly observed or forgetting learned backoff.
pub(super) fn store_response_limits(
    key: &str,
    five: (f32, String),
    seven: (f32, String),
) -> UsageData {
    let entry = update(key, |entry| {
        // Freeze any outstanding probe deadline before replacing last_good.
        entry.retry_not_before_ms = deadline(entry);
        let extra_usage_enabled = entry
            .last_good
            .as_ref()
            .is_some_and(|good| good.extra_usage_enabled);
        entry.last_good = Some(Snapshot {
            fetched_unix_ms: now_ms(),
            five_hour: five.0,
            five_hour_resets_at: Some(five.1),
            seven_day: seven.0,
            seven_day_resets_at: Some(seven.1),
            extra_usage_enabled,
            ..Default::default()
        });
        entry.error = None;
        entry.error_unix_ms = None;
        // These headers did not observe reset eligibility or availability.
        entry.reset_status = None;
    });
    entry_usage(&entry)
}

pub(super) fn clear_auth_failure(key: &str) {
    // Avoid creating a cache entry or writing on every normal token refresh.
    let prefix = format!("{key}:");
    let keys: Vec<_> = load()
        .into_iter()
        .filter_map(|(name, entry)| {
            ((name == key || name.starts_with(&prefix))
                && entry.error.as_deref().is_some_and(is_auth_failure))
            .then_some(name)
        })
        .collect();
    for key in keys {
        update(&key, |entry| {
            if entry.error.as_deref().is_some_and(is_auth_failure) {
                // Preserve a longer provider deadline inherited from an earlier
                // 429, but discard the ordinary authentication retry floor.
                let auth_deadline = entry
                    .error_unix_ms
                    .unwrap_or_else(now_ms)
                    .saturating_add(ERROR_BACKOFF.as_millis() as i64);
                entry.retry_not_before_ms =
                    entry.retry_not_before_ms.filter(|at| *at > auth_deadline);
                entry.error = None;
                entry.error_unix_ms = None;
                // A new login must not inherit the rejected login's quotas.
                entry.last_good = None;
                entry.reset_status = None;
            }
        });
    }
}

pub(super) fn store_success_with_reset_status(
    key: &str,
    data: &UsageData,
    reset_status: Option<serde_json::Value>,
) -> UsageData {
    let snapshot = Snapshot {
        fetched_unix_ms: now_ms(),
        five_hour: data.five_hour,
        five_hour_resets_at: data.five_hour_resets_at.clone(),
        seven_day: data.seven_day,
        seven_day_resets_at: data.seven_day_resets_at.clone(),
        seven_day_opus: data.seven_day_opus,
        model_scoped: data
            .model_scoped
            .iter()
            .map(|w| (w.model_name.clone(), w.utilization, w.resets_at.clone()))
            .collect(),
        extra_usage_enabled: data.extra_usage_enabled,
    };
    let entry = update(key, |entry| {
        // Migrate an old rate-limit record before clearing its error.
        if entry.adaptive_interval_secs == 0 && entry.error.as_deref().is_some_and(is_rate_limit) {
            entry.adaptive_interval_secs = RATE_LIMIT_BACKOFF.as_secs() * 2;
        }
        entry.last_good = Some(snapshot);
        entry.reset_status = reset_status;
        entry.error = None;
        entry.error_unix_ms = None;
        // Do not clear learned slowdown or a provider's outstanding deadline.
    });
    entry_usage(&entry)
}

/// Parse bounded delta-seconds or HTTP-date hints. Invalid values never shorten policy.
fn retry_after_ms(value: &str, now: i64) -> Option<i64> {
    let value = value.trim();
    if value.is_empty() || value.len() > 128 {
        return None;
    }
    if value.bytes().all(|b| b.is_ascii_digit()) {
        let seconds = value.parse::<i64>().ok()?;
        return now.checked_add(seconds.checked_mul(1000)?);
    }
    let date = chrono::DateTime::parse_from_rfc2822(value)
        .ok()?
        .timestamp_millis();
    (date >= now).then_some(date)
}

#[cfg(test)]
pub(super) fn store_error(key: &str, error: &str) {
    store_error_with_hint(key, error, None);
}

pub(super) fn store_error_with_hint(key: &str, error: &str, hint: Option<&str>) -> UsageData {
    let now = now_ms();
    let entry = update(key, |entry| {
        if is_rate_limit(error) {
            entry.adaptive_interval_secs = interval(entry).as_secs().saturating_mul(2).min(3600);
        }
        let delay = if is_rate_limit(error) {
            interval(entry)
        } else {
            ERROR_BACKOFF
        };
        let policy = now.saturating_add(delay.as_millis() as i64);
        let hinted = hint
            .and_then(|hint| retry_after_ms(hint, now))
            .map(|at| at.max(now.saturating_add(RATE_LIMIT_BACKOFF.as_millis() as i64)));
        entry.retry_not_before_ms = Some(
            entry
                .retry_not_before_ms
                .unwrap_or(0)
                .max(policy)
                .max(hinted.unwrap_or(0)),
        );
        entry.error = Some(error.to_string());
        entry.error_unix_ms = Some(now);
    });
    entry_usage(&entry)
}

pub(super) fn is_auth_failure(error: &str) -> bool {
    error.contains("401")
        || error.contains("OAuth token expired")
        || error.contains("previously rejected")
        || crate::auth::refresh_state::error_is_permanent_rejection(error)
}

/// Move persisted data from `from` to `to` (a refreshed token of the same
/// login), unless `to` already has its own entry.
pub(super) fn rename(from: &str, to: &str) {
    let Some(path) = path() else { return };
    let Ok(_lock) = map_lock(&path) else { return };
    let mut map = load();
    let Some(entry) = map.remove(from) else {
        return;
    };
    if let Some(current) = map.get_mut(to) {
        let adaptive_interval_secs = current
            .adaptive_interval_secs
            .max(entry.adaptive_interval_secs);
        let retry_not_before_ms = deadline(current).into_iter().chain(deadline(&entry)).max();
        if entry.last_good.as_ref().map(|good| good.fetched_unix_ms)
            > current.last_good.as_ref().map(|good| good.fetched_unix_ms)
        {
            *current = entry;
        }
        current.retry_not_before_ms = retry_not_before_ms;
        current.adaptive_interval_secs = adaptive_interval_secs;
    } else {
        map.insert(to.to_string(), entry);
    }
    if let Err(error) = crate::storage::write_json_secret(&path, &map) {
        crate::logging::warn(&format!(
            "Could not retain refreshed Claude usage cache: {error:#}"
        ));
    }
}

/// Forget persisted data for a login after a limit reset.
pub(super) fn invalidate(matches: impl Fn(&str) -> bool) {
    let Some(path) = path() else { return };
    let Ok(_lock) = map_lock(&path) else { return };
    let mut map = load();
    for (key, entry) in &mut map {
        if matches(key) {
            // A quota reset invalidates ratios, not provider polling policy.
            entry.retry_not_before_ms = deadline(entry);
            entry.last_good = None;
            if entry.adaptive_interval_secs == 0
                && entry.error.as_deref().is_some_and(is_rate_limit)
            {
                entry.adaptive_interval_secs = RATE_LIMIT_BACKOFF.as_secs();
            }
        }
    }
    let _ = crate::storage::write_json_secret(&path, &map);
}

#[cfg(test)]
mod tests;

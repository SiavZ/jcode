// Purpose: Track last use and API spend by credential source for provider displays.
// Invariants: Read fresh state under the ledger lock before updating totals and roll day and month independently.
// Outbound module/file tree:
// crates/jcode-base/src/provider_activity.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider_activity/tests.rs
// ├── crates/jcode-base/src/provider_activity_oauth.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: serde [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/provider_activity.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-base/src/provider/completion.rs
// ├── crates/jcode-base/src/provider_activity/tests.rs
// ├── crates/jcode-base/src/provider_activity_oauth.rs
// ├── crates/jcode-base/src/usage/api_keys.rs
// ├── crates/jcode-base/src/usage/local_activity.rs
// ├── crates/jcode-base/src/usage/tasks.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker_saved_accounts/management.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker_saved_accounts/tables.rs
// └── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/usage_details.rs
//! Cross-provider activity ledger.
//!
//! Tracks two things per login/credential ("source key"):
//!   1. When jcode last successfully used it (for recency-sorted `/usage`).
//!   2. Locally accumulated API-key spend in USD (day / month / all-time),
//!      mirroring the dollar figures the TUI cost paths compute, since most
//!      providers do not expose per-key spend through their public APIs.
//!
//! Data persists to `~/.jcode/provider_activity.json` and is shared across
//! processes (server records last-used, TUI records spend, `/usage` reads
//! both), so queries re-read the file with a short TTL instead of trusting a
//! process-local cache.
//!
//! ChatGPT and Anthropic OAuth token counts and API-equivalent estimates use
//! separate `openai_oauth_usage.json` and `anthropic_oauth_usage.json` ledgers,
//! written only by provider completion hooks. See [`openai_oauth_usage_summary`]
//! and [`anthropic_oauth_usage_summary`]. These never enter API-key spend.
//!
//! Source key conventions:
//!   - `claude:oauth:<label>` / `claude:api-key`
//!   - `openai:oauth:<label>` / `openai:api-key`
//!   - `openai-compatible:<profile-id>` (DeepSeek, Moonshot, NVIDIA NIM, ...)
//!   - `openrouter`, `jcode`, `copilot`, `gemini`, `cursor`, `bedrock`,
//!     `antigravity`, `azure-openai`

#[path = "provider_activity_oauth.rs"]
mod oauth_usage;
pub use oauth_usage::{
    anthropic_oauth_usage_summary, openai_oauth_usage_summary, record_anthropic_oauth_usage,
    record_openai_oauth_usage,
};

use chrono::{Datelike, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Re-reads of the ledger are throttled to this interval for query paths.
const QUERY_RELOAD_TTL: Duration = Duration::from_secs(2);

/// Skip persisting a new last-used timestamp when the stored one is within
/// this many seconds, so busy sessions do not rewrite the file on every call.
const LAST_USED_WRITE_THROTTLE_SECS: u64 = 30;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ProviderSpend {
    /// `YYYY-MM-DD` the `day_usd` bucket belongs to.
    #[serde(default)]
    pub day_date: String,
    #[serde(default)]
    pub day_usd: f64,
    /// `YYYY-MM` the `month_usd` bucket belongs to.
    #[serde(default)]
    pub month: String,
    #[serde(default)]
    pub month_usd: f64,
    #[serde(default)]
    pub all_time_usd: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ProviderActivityEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used_unix_secs: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spend: Option<ProviderSpend>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ProviderActivityStore {
    #[serde(default)]
    pub entries: HashMap<String, ProviderActivityEntry>,
}

struct CachedStore {
    path: PathBuf,
    loaded_at: Instant,
    store: ProviderActivityStore,
}

static LEDGER: Mutex<Option<CachedStore>> = Mutex::new(None);

fn ledger_path() -> anyhow::Result<PathBuf> {
    Ok(crate::storage::jcode_dir()?.join("provider_activity.json"))
}

// Hold the stable sidecar across read, mutation and atomic replacement.
fn lock_ledger(path: &Path) -> anyhow::Result<File> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path.with_extension("lock"))?;
    lock.lock()?;
    Ok(lock)
}

fn load_ledger<T: serde::de::DeserializeOwned + Default>(path: &Path) -> anyhow::Result<T> {
    if !path.try_exists()? {
        return Ok(T::default());
    }
    crate::storage::read_json(path)
}

fn now_unix_secs() -> u64 {
    Utc::now().timestamp().max(0) as u64
}

fn roll_spend(spend: &mut ProviderSpend) {
    let now = Utc::now();
    let today = now.format("%Y-%m-%d").to_string();
    let month = format!("{}-{:02}", now.year(), now.month());
    if spend.day_date != today {
        spend.day_date = today;
        spend.day_usd = 0.0;
    }
    if spend.month != month {
        spend.month = month;
        spend.month_usd = 0.0;
    }
}

/// Run `mutate` against a freshly loaded copy of the ledger and persist it.
/// Returns without writing when `mutate` reports no change.
fn with_fresh_store(mutate: impl FnOnce(&mut ProviderActivityStore) -> bool) -> anyhow::Result<()> {
    let path = ledger_path()?;
    let mut guard = LEDGER.lock().unwrap_or_else(|e| e.into_inner());
    let _lock = lock_ledger(&path)?;
    let mut store = load_ledger(&path)?;
    if mutate(&mut store) {
        crate::storage::write_json(&path, &store)?;
    }
    *guard = Some(CachedStore {
        path,
        loaded_at: Instant::now(),
        store,
    });
    Ok(())
}

fn cached_store() -> std::sync::MutexGuard<'static, Option<CachedStore>> {
    let mut guard = LEDGER.lock().unwrap_or_else(|e| e.into_inner());
    let reload = ledger_path().and_then(|path| {
        if guard
            .as_ref()
            .is_some_and(|c| c.path == path && c.loaded_at.elapsed() <= QUERY_RELOAD_TTL)
        {
            return Ok(());
        }
        *guard = Some(CachedStore {
            store: load_ledger(&path)?,
            path,
            loaded_at: Instant::now(),
        });
        Ok(())
    });
    if let Err(error) = reload {
        crate::logging::warn(&format!("Could not read provider activity: {error:#}"));
        *guard = None;
    }
    guard
}

fn snapshot_entry(source_key: &str) -> Option<ProviderActivityEntry> {
    cached_store()
        .as_ref()
        .and_then(|cached| cached.store.entries.get(source_key).cloned())
}

/// Record a successful use of a login/credential right now.
pub fn record_use(source_key: &str) {
    let source_key = source_key.trim();
    if source_key.is_empty() {
        return;
    }
    let now = now_unix_secs();
    let source_key = source_key.to_string();
    if let Err(error) = with_fresh_store(move |store| {
        let entry = store.entries.entry(source_key).or_default();
        let throttled = entry
            .last_used_unix_secs
            .map(|prev| now.saturating_sub(prev) < LAST_USED_WRITE_THROTTLE_SECS)
            .unwrap_or(false);
        if throttled {
            return false;
        }
        entry.last_used_unix_secs = Some(now);
        true
    }) {
        crate::logging::warn(&format!("Could not persist provider activity: {error:#}"));
    }
}

/// Accumulate locally computed API-key spend (in USD) for a credential.
pub fn record_spend(source_key: &str, usd: f64) {
    record_call_spend(source_key, [usd]);
}

/// Replace this call's contribution as cumulative usage snapshots arrive.
/// The caller supplies one ordered stream per call, never arbitrary debits.
pub fn record_call_spend(source_key: &str, snapshots: impl IntoIterator<Item = f64>) {
    let source_key = source_key.trim();
    if source_key.is_empty() {
        return;
    }
    let started = Utc::now();
    let day = started.format("%Y-%m-%d").to_string();
    let month = started.format("%Y-%m").to_string();
    let mut previous = 0.0;
    for usd in snapshots {
        if !usd.is_finite() || usd < 0.0 || usd == previous {
            continue;
        }
        let delta = usd - previous;
        let result = with_fresh_store(|store| {
            let entry = store.entries.entry(source_key.to_string()).or_default();
            entry.last_used_unix_secs =
                Some(now_unix_secs().max(entry.last_used_unix_secs.unwrap_or(0)));
            let spend = entry.spend.get_or_insert_with(ProviderSpend::default);
            roll_spend(spend);
            // A correction after midnight must not debit the new day's calls.
            if spend.day_date == day {
                spend.day_usd = (spend.day_usd + delta).max(0.0);
            }
            if spend.month == month {
                spend.month_usd = (spend.month_usd + delta).max(0.0);
            }
            spend.all_time_usd = (spend.all_time_usd + delta).max(0.0);
            true
        });
        match result {
            Ok(()) => previous = usd,
            Err(error) => {
                crate::logging::warn(&format!("Could not persist provider activity: {error:#}"))
            }
        }
    }
}

pub fn last_used_unix_secs(source_key: &str) -> Option<u64> {
    snapshot_entry(source_key)?.last_used_unix_secs
}

/// Spend snapshot with day/month buckets rolled to the current date.
pub fn spend_snapshot(source_key: &str) -> Option<ProviderSpend> {
    let mut spend = snapshot_entry(source_key)?.spend?;
    roll_spend(&mut spend);
    Some(spend)
}

/// All ledger entries (source key -> activity), with spend buckets rolled.
/// Used by `/usage` to surface logins that have been used but have no
/// dedicated usage fetcher (Cursor, Bedrock, Azure, ...).
pub fn all_entries() -> Vec<(String, ProviderActivityEntry)> {
    let guard = cached_store();
    let Some(cached) = guard.as_ref() else {
        return Vec::new();
    };
    let mut entries: Vec<(String, ProviderActivityEntry)> = cached
        .store
        .entries
        .iter()
        .map(|(key, entry)| {
            let mut entry = entry.clone();
            if let Some(spend) = entry.spend.as_mut() {
                roll_spend(spend);
            }
            (key.clone(), entry)
        })
        .collect();
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    entries
}

/// Human-facing display name for a ledger source key, e.g.
/// `openai-compatible:deepseek` -> `DeepSeek (API key)`,
/// `claude:oauth:claude-1` -> `Anthropic (Claude) [claude-1]`.
pub fn display_name_for_source_key(source_key: &str) -> String {
    if let Some(profile_id) = source_key.strip_prefix("openai-compatible:") {
        let name = crate::provider_catalog::openai_compatible_profile_by_id(profile_id)
            .map(|profile| profile.display_name.to_string())
            .unwrap_or_else(|| profile_id.to_string());
        return format!("{} (API key)", name);
    }
    if let Some(label) = source_key.strip_prefix("claude:oauth:") {
        return format!("Anthropic (Claude) [{}]", label);
    }
    if let Some(label) = source_key.strip_prefix("openai:oauth:") {
        return format!("OpenAI (ChatGPT) [{}]", label);
    }
    match source_key {
        "claude:api-key" => "Anthropic API key".to_string(),
        "openai:api-key" => "OpenAI API key".to_string(),
        "openrouter" => "OpenRouter".to_string(),
        "jcode" => "Jcode subscription".to_string(),
        "copilot" => "GitHub Copilot".to_string(),
        "gemini" => "Google Gemini".to_string(),
        "cursor" => "Cursor".to_string(),
        "bedrock" => "AWS Bedrock".to_string(),
        "antigravity" => "Antigravity".to_string(),
        "azure-openai" => "Azure OpenAI".to_string(),
        other => {
            // Slug -> Title Case fallback.
            other
                .split('-')
                .filter(|part| !part.is_empty())
                .map(|part| {
                    let mut chars = part.chars();
                    match chars.next() {
                        Some(first) => first.to_uppercase().to_string() + chars.as_str(),
                        None => String::new(),
                    }
                })
                .collect::<Vec<_>>()
                .join(" ")
        }
    }
}

/// Human-readable relative age such as `just now`, `5m ago`, `3h ago`, `2d ago`.
pub fn format_relative_age(unix_secs: u64) -> String {
    let secs = now_unix_secs().saturating_sub(unix_secs);
    if secs < 60 {
        "just now".to_string()
    } else if secs < 3_600 {
        format!("{}m ago", secs / 60)
    } else if secs < 86_400 {
        let hours = secs / 3_600;
        let minutes = (secs % 3_600) / 60;
        if minutes > 0 {
            format!("{}h {}m ago", hours, minutes)
        } else {
            format!("{}h ago", hours)
        }
    } else {
        format!("{}d ago", secs / 86_400)
    }
}

/// Map a human-facing provider label (e.g. `"DeepSeek"`, `"OpenRouter"`,
/// `"NVIDIA NIM"`) plus the optional `JCODE_RUNTIME_PROVIDER` key onto a
/// ledger source key. Used by spend recorders that only know display names.
pub fn source_key_for_provider_label(label: &str, runtime_provider: Option<&str>) -> String {
    let normalized = label.trim().to_ascii_lowercase();
    let runtime = runtime_provider
        .map(|value| value.trim().to_ascii_lowercase())
        .filter(|value| !value.is_empty());

    // A label that is already a ledger source key names its own profile:
    // `openai-compatible:<id>` is the identity the ledger keys on, and the
    // display-name lookups below cannot recover it (the profile's display name
    // is e.g. `DeepSeek`, and the multiplexing OpenRouter slot reports the
    // transport name for every direct profile). Without this, such a label
    // falls through to the `contains("openai")` branch and is billed to
    // `openai:api-key`.
    if let Some(profile_id) = normalized.strip_prefix("openai-compatible:") {
        let profile_id = profile_id.trim();
        if !profile_id.is_empty() {
            return format!("openai-compatible:{profile_id}");
        }
    }

    // OpenRouter first: the catalog also carries an `openrouter` compatible
    // profile, but the ledger treats the public aggregator as its own bucket.
    if normalized.contains("openrouter") {
        // The OpenRouter slot multiplexes direct profiles; prefer the runtime
        // provider key when it names one.
        if let Some(runtime) = runtime.as_deref()
            && runtime != "openrouter"
            && crate::provider_catalog::openai_compatible_profile_by_id(runtime).is_some()
        {
            return format!("openai-compatible:{}", runtime);
        }
        return "openrouter".to_string();
    }

    // Direct OpenAI-compatible profiles, matched by id or display name.
    for profile in crate::provider_catalog::openai_compatible_profiles() {
        if normalized == profile.id || normalized == profile.display_name.to_ascii_lowercase() {
            return format!("openai-compatible:{}", profile.id);
        }
    }

    if normalized.contains("azure") {
        return "azure-openai".to_string();
    }
    if normalized.contains("bedrock") {
        return "bedrock".to_string();
    }
    if normalized.contains("anthropic") || normalized.contains("claude") {
        return "claude:api-key".to_string();
    }
    if normalized.contains("openai") {
        return "openai:api-key".to_string();
    }
    if normalized.contains("copilot") {
        return "copilot".to_string();
    }
    if normalized.contains("gemini") {
        return "gemini".to_string();
    }
    if normalized.contains("cursor") {
        return "cursor".to_string();
    }

    // Fallback: slug of the display name so unknown providers still bucket
    // consistently.
    let slug: String = normalized
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .split('-')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    if slug.is_empty() {
        "unknown".to_string()
    } else {
        slug
    }
}

#[cfg(test)]
mod tests;

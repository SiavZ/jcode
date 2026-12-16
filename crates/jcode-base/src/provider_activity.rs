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
mod tests {
    use super::*;
    use std::ffi::OsString;

    fn lock_env() -> std::sync::MutexGuard<'static, ()> {
        crate::storage::lock_test_env()
    }

    struct EnvVarGuard {
        key: &'static str,
        prev: Option<OsString>,
    }

    impl EnvVarGuard {
        fn set(key: &'static str, value: impl AsRef<std::ffi::OsStr>) -> Self {
            let prev = jcode_env::var_os(key);
            crate::env::set_var(key, value);
            Self { key, prev }
        }
    }

    impl Drop for EnvVarGuard {
        fn drop(&mut self) {
            if let Some(prev) = &self.prev {
                crate::env::set_var(self.key, prev);
            } else {
                crate::env::remove_var(self.key);
            }
        }
    }

    fn clear_ledger_cache() {
        if let Ok(mut guard) = LEDGER.lock() {
            *guard = None;
        }
    }

    #[test]
    fn record_use_and_spend_roundtrip_under_jcode_home() {
        let _env_lock = lock_env();
        clear_ledger_cache();
        let temp = tempfile::tempdir().expect("tempdir");
        let _home = EnvVarGuard::set("JCODE_HOME", temp.path().as_os_str());

        record_use("claude:oauth:claude-1");
        record_spend("claude:api-key", 0.25);
        record_spend("claude:api-key", 0.50);

        let used = last_used_unix_secs("claude:oauth:claude-1").expect("last used recorded");
        assert!(now_unix_secs().saturating_sub(used) < 5);

        let spend = spend_snapshot("claude:api-key").expect("spend recorded");
        assert!((spend.day_usd - 0.75).abs() < 1e-9);
        assert!((spend.all_time_usd - 0.75).abs() < 1e-9);
        // Spend also bumps recency.
        assert!(last_used_unix_secs("claude:api-key").is_some());

        // Persisted to disk, not just memory.
        clear_ledger_cache();
        let spend = spend_snapshot("claude:api-key").expect("spend reloaded from disk");
        assert!((spend.all_time_usd - 0.75).abs() < 1e-9);
    }

    #[test]
    fn late_cache_details_replace_only_the_current_calls_spend() {
        let home = tempfile::tempdir().unwrap();
        let _pin = crate::storage::pin_jcode_dir_to(home.path().to_owned());
        let key = "openai:api-key";
        record_spend(key, 0.25);
        record_call_spend(key, [0.100, 0.046, 0.046, -1.0, f64::NAN]);
        record_call_spend(key, [0.100, 0.0]);
        clear_ledger_cache();
        let spend = spend_snapshot(key).unwrap();
        for total in [spend.day_usd, spend.month_usd, spend.all_time_usd] {
            assert!((total - 0.296).abs() < 1e-9, "{total}");
        }
    }

    #[test]
    fn concurrent_processes_preserve_spend_and_recency() {
        if let Some(home) = jcode_env::var_os("JCODE_ACTIVITY_TEST_HOME") {
            let _home = crate::storage::pin_jcode_dir_to(home.into());
            record_use(&std::process::id().to_string());
            for _ in 0..15 {
                record_spend("shared", 0.25);
            }
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let executable = std::env::current_exe().unwrap();
        let mut children = Vec::new();
        for _ in 0..4 {
            children.push(
                jcode_env::command(&executable)
                    .args([
                        "--exact",
                        "provider_activity::tests::concurrent_processes_preserve_spend_and_recency",
                    ])
                    .env("JCODE_ACTIVITY_TEST_HOME", dir.path())
                    .stdout(std::process::Stdio::null())
                    .spawn()
                    .unwrap(),
            );
        }
        for child in &mut children {
            assert!(child.wait().unwrap().success());
        }
        let store: ProviderActivityStore =
            crate::storage::read_json(&dir.path().join("provider_activity.json")).unwrap();
        assert_eq!(store.entries.len(), 5);
        assert_eq!(
            store.entries["shared"].spend.as_ref().unwrap().all_time_usd,
            15.0
        );
    }

    #[test]
    fn failed_updates_preserve_the_ledger_and_do_not_cache_unwritten_spend() {
        let dir = tempfile::tempdir().unwrap();
        let _home = crate::storage::pin_jcode_dir_to(dir.path().to_owned());
        let path = ledger_path().unwrap();
        std::fs::write(&path, "broken").unwrap();
        assert!(with_fresh_store(|_| true).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "broken");
        std::fs::remove_file(&path).unwrap();
        assert!(
            with_fresh_store(|store| {
                store
                    .entries
                    .insert("unwritten".into(), ProviderActivityEntry::default());
                // Block replacement and the Windows rename to the backup path.
                std::fs::create_dir(&path).unwrap();
                std::fs::create_dir(path.with_extension("bak")).unwrap();
                true
            })
            .is_err()
        );
        std::fs::remove_dir(&path).unwrap();
        assert!(snapshot_entry("unwritten").is_none());
    }

    #[test]
    fn record_spend_ignores_invalid_amounts() {
        let _env_lock = lock_env();
        clear_ledger_cache();
        let temp = tempfile::tempdir().expect("tempdir");
        let _home = EnvVarGuard::set("JCODE_HOME", temp.path().as_os_str());

        record_spend("openai:api-key", 0.0);
        record_spend("openai:api-key", -1.0);
        record_spend("openai:api-key", f64::NAN);
        assert!(spend_snapshot("openai:api-key").is_none());
    }

    #[test]
    fn source_key_mapping_covers_known_providers() {
        assert_eq!(
            source_key_for_provider_label("DeepSeek", None),
            "openai-compatible:deepseek"
        );
        assert_eq!(
            source_key_for_provider_label("Moonshot AI", None),
            "openai-compatible:moonshotai"
        );
        assert_eq!(
            source_key_for_provider_label("OpenRouter", None),
            "openrouter"
        );
        assert_eq!(
            source_key_for_provider_label("OpenRouter", Some("deepseek")),
            "openai-compatible:deepseek"
        );
        assert_eq!(
            source_key_for_provider_label("Anthropic", None),
            "claude:api-key"
        );
        assert_eq!(
            source_key_for_provider_label("OpenAI", None),
            "openai:api-key"
        );
        assert_eq!(
            source_key_for_provider_label("Some Custom Endpoint", None),
            "some-custom-endpoint"
        );
    }

    /// A label can already *be* a ledger source key: the `History` payload
    /// reports the session's provider key, which for a direct profile is
    /// `openai-compatible:<id>`. That key must survive the mapping; otherwise
    /// it falls through to `contains("openai")` and the spend is attributed to
    /// `openai:api-key` instead of the profile that served the request (#1286).
    #[test]
    fn source_key_mapping_keeps_an_already_prefixed_profile_key() {
        assert_eq!(
            source_key_for_provider_label("openai-compatible:deepseek", None),
            "openai-compatible:deepseek"
        );
        assert_eq!(
            source_key_for_provider_label("OpenAI-Compatible:NVIDIA-NIM", None),
            "openai-compatible:nvidia-nim"
        );
        // An empty profile id is not a profile key; it keeps the old fallback.
        assert_eq!(
            source_key_for_provider_label("openai-compatible:", None),
            "openai:api-key"
        );
    }

    #[test]
    fn relative_age_formatting() {
        let now = now_unix_secs();
        assert_eq!(format_relative_age(now), "just now");
        assert_eq!(format_relative_age(now - 120), "2m ago");
        assert_eq!(format_relative_age(now - 3_600), "1h ago");
        assert_eq!(format_relative_age(now - 2 * 86_400), "2d ago");
    }
}

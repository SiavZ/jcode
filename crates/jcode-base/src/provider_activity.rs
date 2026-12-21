// Purpose: Track last use and API spend by credential source for provider displays.
// Invariants: Read fresh state under the ledger lock before updating totals and roll day and month independently.
// Outbound module/file tree:
// crates/jcode-base/src/provider_activity.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider_activity/tests.rs
// ├── crates/jcode-base/src/provider_activity_oauth.rs
// ├── crates/jcode-base/src/provider_activity_response.rs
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
//!      calculated at provider completion (not by attached clients), since most
//!      providers do not expose per-key spend through their public APIs.
//!
//! Data persists to `~/.jcode/provider_activity.json` and is shared across
//! processes. Writers hold a stable sidecar lock across read/modify/atomic
//! replacement. Readers always take a fresh snapshot of the current home.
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

#[path = "provider_activity_response.rs"]
mod response;
pub use response::{AttemptUsage, ResponseUsage, UsageDestination, anthropic_credential_label};

#[path = "provider_activity_oauth.rs"]
mod oauth_usage;
pub use oauth_usage::{
    anthropic_oauth_usage_summary, openai_oauth_usage_summary, record_anthropic_oauth_usage,
    record_openai_oauth_usage, record_openai_oauth_usage_with_writes,
};

use anyhow::Result;
use chrono::{Local, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::path::{Path, PathBuf};

/// Skip persisting a new last-used timestamp when the stored one is within
/// this many seconds, so busy sessions do not rewrite the file on every call.
const LAST_USED_WRITE_THROTTLE_SECS: u64 = 30;

// These compatible profiles exist for provider-doctor probes. Their actual
// login targets are the native providers with the same credential, unlike a
// custom compatible endpoint or the separate Gemini-compatible transport.
const NATIVE_PROFILE_ALIASES: [(&str, &str); 3] = [
    ("openai-api", "openai:api-key"),
    ("anthropic-api", "claude:api-key"),
    ("openrouter", "openrouter"),
];

pub(crate) fn native_profile_source_key(id: &str) -> Option<&'static str> {
    NATIVE_PROFILE_ALIASES
        .iter()
        .find_map(|&(alias, key)| (id == alias).then_some(key))
}

fn canonical_source_key(key: &str) -> &str {
    let key = key.trim();
    key.strip_prefix("openai-compatible:")
        .and_then(native_profile_source_key)
        .unwrap_or(key)
}

pub fn profile_source_key(id: &str) -> String {
    native_profile_source_key(id)
        .map(str::to_owned)
        .unwrap_or_else(|| format!("openai-compatible:{id}"))
}

/// A plan key is still an HTTP API key, but it is not a metered login.
/// Z.AI also supports pay-as-you-go, so it needs a route or quota check.
pub fn subscription_profile(id: &str) -> bool {
    matches!(
        id,
        "kimi"
            | "opencode-go"
            | "alibaba-coding-plan"
            | "muse-subscription"
            | "grok-build"
            | "jcode"
    )
}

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
    /// Requests with no reliable cost are not zero-dollar requests. Keep
    /// coverage for each window independently of the sum of known costs.
    #[serde(default)]
    pub day_unpriced_requests: u64,
    #[serde(default)]
    pub month_unpriced_requests: u64,
    #[serde(default)]
    pub all_time_unpriced_requests: u64,
}

impl ProviderSpend {
    fn valid_amounts(&self) -> bool {
        [self.day_usd, self.month_usd, self.all_time_usd]
            .into_iter()
            .all(|usd| usd.is_finite() && usd >= 0.0)
    }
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
    pub entries: HashMap<String, ProviderActivityEntry>,
}

fn ledger_path() -> Result<PathBuf> {
    Ok(crate::storage::jcode_dir()?.join("provider_activity.json"))
}

fn parse_store(data: &[u8]) -> Result<ProviderActivityStore> {
    let store: ProviderActivityStore = serde_json::from_slice(data)?;
    anyhow::ensure!(
        store.entries.values().all(|entry| entry
            .spend
            .as_ref()
            .is_none_or(ProviderSpend::valid_amounts)),
        "invalid amount in provider activity ledger"
    );
    Ok(store)
}

fn load_store(path: &Path, locked_for_update: bool) -> Result<ProviderActivityStore> {
    let data = match fs::read(path) {
        Ok(data) => data,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Default::default()),
        Err(error) => return Err(error.into()),
    };
    // storage::read_json repairs a corrupt primary in place. A reader doing
    // that could overwrite a concurrent commit, so recover read-only instead.
    // Never turn a damaged or unreadable ledger into an empty write.
    parse_store(&data).or_else(|error| {
        let backup = path.with_extension("bak");
        if !backup.try_exists()? {
            return Err(error);
        }
        let recovered = parse_store(&fs::read(&backup)?)?;
        if locked_for_update {
            // Promote the known-good version before write_json rotates the
            // primary into .bak. A failed commit then still has a good copy.
            fs::rename(backup, path)?;
        }
        Ok(recovered)
    })
}

fn now_unix_secs() -> u64 {
    Utc::now().timestamp().max(0) as u64
}

fn roll_spend(spend: &mut ProviderSpend, date: NaiveDate) {
    let today = date.to_string();
    let month = date.format("%Y-%m").to_string();
    if spend.day_date != today {
        spend.day_date = today;
        spend.day_usd = 0.0;
        spend.day_unpriced_requests = 0;
    }
    if spend.month != month {
        spend.month = month;
        spend.month_usd = 0.0;
        spend.month_unpriced_requests = 0;
    }
}

// Hold the stable sidecar across read, mutation and atomic replacement.
// Lock the stable sidecar, not the JSON inode replaced by write_json.
fn lock_ledger(path: &Path) -> Result<File> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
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

/// Run `mutate` against a freshly loaded copy of the ledger and persist it.
/// Returns without writing when `mutate` reports no change.
fn update_store(
    path: &Path,
    mutate: impl FnOnce(&mut ProviderActivityStore) -> bool,
) -> Result<()> {
    let _lock = lock_ledger(path)?;
    let mut store = load_store(path, true)?;
    if mutate(&mut store) {
        crate::storage::write_json(path, &store)?;
    }
    Ok(())
}

fn with_fresh_store(mutate: impl FnOnce(&mut ProviderActivityStore) -> bool) {
    if let Err(error) = ledger_path().and_then(|path| update_store(&path, mutate)) {
        crate::logging::warn(&format!("Could not persist provider activity: {error:#}"));
    }
}

/// Record a successful use of a login/credential right now.
pub fn record_use(source_key: &str) {
    let source_key = canonical_source_key(source_key);
    if source_key.is_empty() {
        return;
    }
    with_fresh_store(|store| {
        let now = now_unix_secs();
        let entry = store.entries.entry(source_key.to_owned()).or_default();
        let throttled = entry
            .last_used_unix_secs
            .map(|prev| now.saturating_sub(prev) < LAST_USED_WRITE_THROTTLE_SECS)
            .unwrap_or(false);
        if throttled {
            return false;
        }
        entry.last_used_unix_secs = Some(now);
        true
    });
}

/// Accumulate locally computed API-key spend (in USD) for a credential.
pub fn record_spend(source_key: &str, usd: f64) {
    if !usd.is_finite() || usd <= 0.0 {
        return;
    }
    record_api_request(source_key, Some(usd));
}

/// Replace this call's contribution as cumulative usage snapshots arrive.
/// The caller supplies one ordered stream per call, never arbitrary debits.
pub fn record_call_spend(source_key: &str, snapshots: impl IntoIterator<Item = f64>) {
    let source_key = canonical_source_key(source_key);
    if source_key.is_empty() || source_key.contains(":oauth:") {
        return;
    }
    let started = Local::now().date_naive();
    let day = started.to_string();
    let month = started.format("%Y-%m").to_string();
    let mut previous = 0.0;
    for usd in snapshots {
        if !usd.is_finite() || usd < 0.0 || usd == previous {
            continue;
        }
        let delta = usd - previous;
        let result = ledger_path().and_then(|path| {
            update_store(&path, |store| {
                let entry = store.entries.entry(source_key.to_owned()).or_default();
                entry.last_used_unix_secs =
                    Some(now_unix_secs().max(entry.last_used_unix_secs.unwrap_or(0)));
                let spend = entry.spend.get_or_insert_with(ProviderSpend::default);
                roll_spend(spend, Local::now().date_naive());
                // A correction after midnight must not debit the new day's calls.
                if spend.day_date == day {
                    spend.day_usd = (spend.day_usd + delta).max(0.0);
                }
                if spend.month == month {
                    spend.month_usd = (spend.month_usd + delta).max(0.0);
                }
                spend.all_time_usd = (spend.all_time_usd + delta).max(0.0);
                spend.valid_amounts()
            })
        });
        match result {
            Ok(()) => previous = usd,
            Err(error) => {
                crate::logging::warn(&format!("Could not persist provider activity: {error:#}"))
            }
        }
    }
}

/// Record one API-key request whose price or token coverage is unknown.
pub fn record_unpriced_spend(source_key: &str) {
    record_api_request(source_key, None);
}

fn record_api_request(source_key: &str, usd: Option<f64>) {
    let source_key = canonical_source_key(source_key);
    if source_key.is_empty() || source_key.contains(":oauth:") {
        return;
    }
    with_fresh_store(|store| {
        let now = Local::now();
        let entry = store.entries.entry(source_key.to_owned()).or_default();
        // Spend implies use; keep recency in the same write.
        entry.last_used_unix_secs = Some(now.timestamp().max(0) as u64);
        let spend = entry.spend.get_or_insert_with(ProviderSpend::default);
        roll_spend(spend, now.date_naive());
        if let Some(usd) = usd {
            spend.day_usd += usd;
            spend.month_usd += usd;
            spend.all_time_usd += usd;
        } else {
            spend.day_unpriced_requests = spend.day_unpriced_requests.saturating_add(1);
            spend.month_unpriced_requests = spend.month_unpriced_requests.saturating_add(1);
            spend.all_time_unpriced_requests = spend.all_time_unpriced_requests.saturating_add(1);
        }
        // Never serialize an overflow as JSON null and ruin the entire ledger.
        spend.valid_amounts()
    });
}

fn activity_snapshot() -> Result<ProviderActivityStore> {
    let mut store = load_store(&ledger_path()?, false)?;
    let date = Local::now().date_naive();
    for entry in store.entries.values_mut() {
        if let Some(spend) = entry.spend.as_mut() {
            roll_spend(spend, date);
        }
    }
    // Old TUI versions wrote some native charges under the probe profile.
    // Combine only after rolling both sides, and only in this read-only view.
    for (profile, key) in NATIVE_PROFILE_ALIASES {
        let Some(alias) = store
            .entries
            .remove(&format!("openai-compatible:{profile}"))
        else {
            continue;
        };
        let entry = store.entries.entry(key.into()).or_default();
        entry.last_used_unix_secs = entry.last_used_unix_secs.max(alias.last_used_unix_secs);
        if let Some(old) = alias.spend {
            if let Some(spend) = &mut entry.spend {
                spend.day_usd += old.day_usd;
                spend.month_usd += old.month_usd;
                spend.all_time_usd += old.all_time_usd;
                spend.day_unpriced_requests = spend
                    .day_unpriced_requests
                    .saturating_add(old.day_unpriced_requests);
                spend.month_unpriced_requests = spend
                    .month_unpriced_requests
                    .saturating_add(old.month_unpriced_requests);
                spend.all_time_unpriced_requests = spend
                    .all_time_unpriced_requests
                    .saturating_add(old.all_time_unpriced_requests);
                anyhow::ensure!(spend.valid_amounts(), "provider spend overflow");
            } else {
                entry.spend = Some(old);
            }
        }
    }
    Ok(store)
}

/// A missing file is an empty ledger. A failed read is unknown, so reports
/// must not substitute an empty store or zero spend for `None`.
pub(crate) fn activity_snapshot_or_warn() -> Option<ProviderActivityStore> {
    match activity_snapshot() {
        Ok(store) => Some(store),
        Err(error) => {
            crate::logging::warn(&format!("Could not read provider activity: {error:#}"));
            None
        }
    }
}

pub fn last_used_unix_secs(source_key: &str) -> Option<u64> {
    activity_snapshot_or_warn()?
        .entries
        .get(canonical_source_key(source_key))?
        .last_used_unix_secs
}

/// Spend snapshot with day/month buckets rolled to the current date.
pub fn spend_snapshot(source_key: &str) -> Option<ProviderSpend> {
    activity_snapshot_or_warn()?
        .entries
        .remove(canonical_source_key(source_key))?
        .spend
}

/// All ledger entries (source key -> activity), with spend buckets rolled.
pub fn all_entries() -> Vec<(String, ProviderActivityEntry)> {
    let Some(store) = activity_snapshot_or_warn() else {
        return Vec::new();
    };
    let mut entries: Vec<_> = store.entries.into_iter().collect();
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
    let label = label.trim();
    // An explicit login must never fall through to the API-key branches.
    // The account label itself is case-sensitive.
    if label.starts_with("claude:oauth:") || label.starts_with("openai:oauth:") {
        return label.to_owned();
    }
    let normalized = label.to_ascii_lowercase();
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
            return profile_source_key(profile_id);
        }
    }

    // OpenRouter first: the catalog also carries an `openrouter` compatible
    // profile, but the ledger treats the public aggregator as its own bucket.
    if normalized.contains("openrouter") {
        // The OpenRouter slot multiplexes direct profiles; prefer the runtime
        // provider key when it names one.
        if let Some(runtime) = runtime.as_deref() {
            if let Some(id) = runtime.strip_prefix("openai-compatible:")
                && !id.is_empty()
            {
                return profile_source_key(id);
            }
            if native_profile_source_key(runtime).is_none()
                && crate::provider_catalog::openai_compatible_profile_by_id(runtime).is_some()
            {
                return profile_source_key(runtime);
            }
        }
        return "openrouter".to_string();
    }

    // Direct OpenAI-compatible profiles, matched by id or display name.
    for profile in crate::provider_catalog::openai_compatible_profiles() {
        if normalized == profile.id || normalized == profile.display_name.to_ascii_lowercase() {
            return profile_source_key(profile.id);
        }
    }

    if normalized.contains("azure") {
        return "azure-openai".to_string();
    }
    if normalized.contains("bedrock") {
        return "bedrock".to_string();
    }
    if normalized == "openai compatible" {
        return profile_source_key(crate::provider_catalog::OPENAI_COMPAT_PROFILE.id);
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

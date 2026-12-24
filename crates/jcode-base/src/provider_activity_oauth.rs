// Purpose: Accumulate per-login OpenAI and Claude token totals and equivalent API cost.
// Invariants: Keep subscription estimates separate from API spend and retain unknown pricing.
// Outbound module/file tree:
// crates/jcode-base/src/provider_activity_oauth.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider_activity.rs
// ├── crates/jcode-base/src/provider_activity_oauth/tests.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-core/src/util.rs
// ├── crates/jcode-provider-core/src/pricing.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: serde [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/provider_activity_oauth.rs
// ├── crates/jcode-base/src/provider_activity.rs
// ├── crates/jcode-base/src/provider_activity_oauth/tests.rs
// ├── crates/jcode-base/src/provider_activity_oauth/tests/pricing.rs
// ├── crates/jcode-base/src/usage/local_activity.rs
// ├── crates/jcode-base/src/usage/local_activity/tests.rs
// ├── crates/jcode-base/src/usage/tests/accounts.rs
// ├── crates/jcode-base/src/usage/tests/subscriptions.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_usage_recording.rs
// └── crates/jcode-tui/src/tui/app/tests/live_api_cost/receipt_history.rs
//! Recorded OAuth usage, deliberately separate from the API-key spend ledger.
//! A stable sidecar lock serializes read/modify/atomic-replace across processes.
use crate::provider::pricing::UsagePricing;
use chrono::{DateTime, Local, Utc};
use jcode_core::util::format_number_u64;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::Path};

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default)]
struct Totals {
    requests: u64,
    input: u64,
    output: u64,
    // At least one response reported this direction, including explicit zero.
    // None is reserved for ledgers predating directional evidence.
    #[serde(skip_serializing_if = "Option::is_none")]
    input_reported: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    output_reported: Option<bool>,
    cached: u64,
    #[serde(default, skip_serializing_if = "is_zero")]
    cache_creation: u64,
    known_usd: f64,
    unpriced_requests: u64,
    incomplete_requests: u64,
}

fn is_zero(value: &u64) -> bool {
    *value == 0
}

fn format_usage_tokens(tokens: u64) -> String {
    for (unit, suffix) in [
        (1_000_000_000_000_000_000_u64, "Quint"),
        (1_000_000_000_000_000, "Quad"),
        (1_000_000_000_000, "Tril"),
        (1_000_000_000, "Bil"),
        (1_000_000, "Mil"),
    ] {
        if tokens >= unit {
            return format!("{:.3} {}", tokens as f64 / unit as f64, suffix);
        }
    }
    format_number_u64(tokens)
}

impl Totals {
    fn reported(&self) -> (bool, bool) {
        // A legacy zero is ambiguous unless at least one request was complete.
        let complete = self.requests > self.incomplete_requests;
        (
            self.input_reported.unwrap_or(complete || self.input > 0),
            self.output_reported.unwrap_or(complete || self.output > 0),
        )
    }

    fn add(&mut self, other: &Self) {
        let (input, output) = self.reported();
        let (more_input, more_output) = other.reported();
        self.input_reported = Some(input || more_input);
        self.output_reported = Some(output || more_output);
        self.requests = self.requests.saturating_add(other.requests);
        self.input = self.input.saturating_add(other.input);
        self.output = self.output.saturating_add(other.output);
        self.cached = self.cached.saturating_add(other.cached);
        self.cache_creation = self.cache_creation.saturating_add(other.cache_creation);
        self.known_usd += other.known_usd;
        self.unpriced_requests = self
            .unpriced_requests
            .saturating_add(other.unpriced_requests);
        self.incomplete_requests = self
            .incomplete_requests
            .saturating_add(other.incomplete_requests);
    }

    fn display(&self) -> String {
        if self.requests == 0 {
            return "No recorded usage".into();
        }
        let estimate = if self.known_usd > 0.0 && self.known_usd < 0.01 {
            "<$0.01 est.".to_string()
        } else {
            format!("${:.2} est.", self.known_usd)
        };
        let cost = if self.unpriced_requests == self.requests && self.known_usd == 0.0 {
            format!(
                "cost unknown ({} unpriced)",
                format_number_u64(self.unpriced_requests)
            )
        } else if self.unpriced_requests > 0 {
            format!(
                "{} + unknown cost ({} unpriced)",
                estimate,
                format_number_u64(self.unpriced_requests)
            )
        } else {
            estimate
        };
        let partial = if self.incomplete_requests > 0 {
            " · partial tokens"
        } else {
            ""
        };
        let (input, output) = self.reported();
        if !input && !output && self.cached == 0 && self.cache_creation == 0 {
            return format!("tokens unknown · {cost}{partial}");
        }
        let direction = |reported: bool, count| {
            if reported {
                format_usage_tokens(count)
            } else {
                "unknown".into()
            }
        };
        let cached = if self.cached > 0 {
            format!(" · {} cached", format_usage_tokens(self.cached))
        } else {
            String::new()
        };
        let created = if self.cache_creation > 0 {
            format!(
                " · {} cache creation",
                format_usage_tokens(self.cache_creation)
            )
        } else {
            String::new()
        };
        format!(
            "{} in · {} out{}{} · {}{}",
            direction(input, self.input),
            direction(output, self.output),
            cached,
            created,
            cost,
            partial
        )
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct AccountUsage {
    first_recorded: Option<i64>,
    lifetime: Totals,
    // Local calendar dates, not fixed 24-hour windows, so DST is respected.
    days: BTreeMap<String, Totals>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Store {
    accounts: BTreeMap<String, AccountUsage>,
}

fn path() -> anyhow::Result<std::path::PathBuf> {
    Ok(crate::storage::jcode_dir()?.join("openai_oauth_usage.json"))
}

fn load(path: &Path) -> anyhow::Result<Store> {
    load_store(path, false)
}

fn load_store(path: &Path, locked_for_update: bool) -> anyhow::Result<Store> {
    let data = match std::fs::read(path) {
        Ok(data) => data,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Store::default()),
        Err(error) => return Err(error.into()),
    };
    // storage::read_json repairs the primary in place. A /usage reader doing
    // that could overwrite a concurrent writer's freshly committed totals.
    serde_json::from_slice(&data).or_else(|error| {
        let backup = path.with_extension("bak");
        if !backup.try_exists()? {
            return Err(error.into());
        }
        let recovered = serde_json::from_slice(&std::fs::read(&backup)?)?;
        if locked_for_update {
            // write_json rotates the primary into .bak. Promote the good copy
            // first, so even a failed write cannot leave only corrupt data.
            std::fs::rename(backup, path)?;
        }
        Ok(recovered)
    })
}

fn update(path: &Path, label: &str, totals: &Totals, now: DateTime<Local>) -> anyhow::Result<()> {
    let _lock = super::lock_ledger(path)?;
    let mut store = load_store(path, true)?;
    let account = store.accounts.entry(label.to_string()).or_default();
    account.first_recorded = Some(
        account
            .first_recorded
            .map_or(now.timestamp(), |first| first.min(now.timestamp())),
    );
    account.lifetime.add(totals);
    account
        .days
        .entry(now.format("%Y-%m-%d").to_string())
        .or_default()
        .add(totals);
    crate::storage::write_json(path, &store)?;
    Ok(()) // Dropping the stable lock file releases the OS lock.
}

fn openai_priced_usage(
    model: &str,
    tier: Option<&str>,
    input: Option<u64>,
    output: Option<u64>,
    cached: Option<u64>,
    created: Option<u64>,
) -> Totals {
    let cached = cached.unwrap_or(0);
    let created = created.unwrap_or(0);
    let complete = input
        .zip(output)
        .is_some_and(|(n, _)| cached.checked_add(created).is_some_and(|c| c <= n));
    let cost = input.zip(output).and_then(|(i, o)| {
        UsagePricing::resolve("openai:api-key", model, tier)?.cost_for_usage(i, o, cached, created)
    });
    Totals {
        requests: 1,
        input: input.unwrap_or(0),
        output: output.unwrap_or(0),
        input_reported: Some(input.is_some()),
        output_reported: Some(output.is_some()),
        cached,
        cache_creation: created,
        known_usd: cost.unwrap_or(0.0),
        unpriced_requests: u64::from(cost.is_none()),
        incomplete_requests: u64::from(!complete),
    }
}

/// Record an authoritative Responses API terminal usage event. `input` includes
/// cached input and `output` includes reasoning. This is not subscription spend.
/// The caller must capture the credential label before sending the request and
/// call once per response, not from a UI or from cumulative session usage.
pub fn record_openai_oauth_usage(
    label: &str,
    model: &str,
    tier: Option<&str>,
    input: Option<u64>,
    output: Option<u64>,
    cached: Option<u64>,
) {
    record_openai_oauth_usage_with_writes(label, model, tier, input, output, cached, None)
}

/// Responses reports cache reads and writes *inside* input. Never infer writes
/// from uncached tokens or add reasoning tokens to the output a second time.
pub fn record_openai_oauth_usage_with_writes(
    label: &str,
    model: &str,
    tier: Option<&str>,
    input: Option<u64>,
    output: Option<u64>,
    cached: Option<u64>,
    created: Option<u64>,
) {
    if label.trim().is_empty() {
        return;
    }
    let totals = openai_priced_usage(model, tier, input, output, cached, created);
    let result = path().and_then(|path| update(&path, label, &totals, Local::now()));
    if let Err(error) = result {
        crate::logging::warn(&format!(
            "Could not persist recorded ChatGPT usage: {error}"
        ));
    }
}

/// Today means since local midnight. Lifetime means recorded usage since this
/// tracker began, not the account's lifetime subscription usage or billed cost.
/// Unknown prices are explicitly reported, never silently presented as zero.
pub fn openai_oauth_usage_summary(label: &str) -> Vec<(String, String)> {
    let store = match path().and_then(|path| load(&path)) {
        Ok(store) => store,
        Err(_) => {
            return ["Today", "Lifetime"]
                .into_iter()
                .map(|key| (key.into(), "Usage unavailable (unreadable ledger)".into()))
                .collect();
        }
    };
    summary(&store, label, Local::now())
}

fn anthropic_path() -> anyhow::Result<std::path::PathBuf> {
    Ok(crate::storage::jcode_dir()?.join("anthropic_oauth_usage.json"))
}

#[allow(clippy::too_many_arguments)]
fn anthropic_priced_usage(
    model: &str,
    input: Option<u64>,
    output: Option<u64>,
    cache_read: Option<u64>,
    cache_creation: Option<u64>,
    tier: Option<&str>,
    cache_creation_5m: Option<u64>,
    cache_creation_1h: Option<u64>,
) -> Totals {
    let cached = cache_read.unwrap_or(0);
    let five = cache_creation_5m.unwrap_or(0);
    let hour = cache_creation_1h.unwrap_or(0);
    let created = cache_creation
        .or_else(|| five.checked_add(hour))
        .unwrap_or(0);
    let complete = input.zip(output).is_some_and(|(n, _)| {
        n.checked_add(cached)
            .and_then(|n| n.checked_add(created))
            .is_some()
    });
    let cost = input.zip(output).and_then(|(i, o)| {
        UsagePricing::resolve("claude:api-key", model, tier)?
            .anthropic_cost(i, o, cached, created, five, hour)
    });
    Totals {
        requests: 1,
        input: input
            .unwrap_or(0)
            .saturating_add(cached)
            .saturating_add(created),
        output: output.unwrap_or(0),
        input_reported: Some(input.is_some()),
        output_reported: Some(output.is_some()),
        cached,
        cache_creation: created,
        known_usd: cost.map_or(0.0, |(usd, _)| usd),
        unpriced_requests: u64::from(!matches!(cost, Some((_, true)))),
        incomplete_requests: u64::from(!complete),
    }
}

/// Record one authoritative Anthropic OAuth completion against its captured
/// credential label. Input excludes both cache reads and cache creation.
/// Tier is passed to the shared pricing helper. Cache-write costs are known
/// only when the 5-minute and 1-hour breakdown sums to total cache creation.
#[allow(clippy::too_many_arguments)]
pub fn record_anthropic_oauth_usage(
    label: &str,
    model: &str,
    input: Option<u64>,
    output: Option<u64>,
    cache_read: Option<u64>,
    cache_creation: Option<u64>,
    tier: Option<&str>,
    cache_creation_5m: Option<u64>,
    cache_creation_1h: Option<u64>,
) {
    if label.trim().is_empty() {
        return;
    }
    let totals = anthropic_priced_usage(
        model,
        input,
        output,
        cache_read,
        cache_creation,
        tier,
        cache_creation_5m,
        cache_creation_1h,
    );
    if let Err(error) =
        anthropic_path().and_then(|path| update(&path, label, &totals, Local::now()))
    {
        crate::logging::warn(&format!(
            "Could not persist recorded Anthropic OAuth usage: {error}"
        ));
    }
}

/// Local-day and lifetime recorded usage, separate from API-key spend.
pub fn anthropic_oauth_usage_summary(label: &str) -> Vec<(String, String)> {
    let store = match anthropic_path().and_then(|path| load(&path)) {
        Ok(store) => store,
        Err(_) => {
            return ["Today", "Lifetime"]
                .into_iter()
                .map(|key| (key.into(), "Usage unavailable (unreadable ledger)".into()))
                .collect();
        }
    };
    summary(&store, label, Local::now())
}

fn summary(store: &Store, label: &str, now: DateTime<Local>) -> Vec<(String, String)> {
    let empty = AccountUsage::default();
    let account = store.accounts.get(label).unwrap_or(&empty);
    let today = account
        .days
        .get(&now.format("%Y-%m-%d").to_string())
        .cloned()
        .unwrap_or_default();
    let mut lifetime = account.lifetime.display();
    if let Some(first) = account
        .first_recorded
        .and_then(|ts| DateTime::<Utc>::from_timestamp(ts, 0))
    {
        lifetime.push_str(&format!(
            " · since {}",
            first.with_timezone(&Local).format("%Y-%m-%d")
        ));
    }
    vec![
        ("Today".into(), today.display()),
        ("Lifetime".into(), lifetime),
        (
            "Tracking".into(),
            "Jcode only · API-equivalent cost, not a bill · today starts at local midnight".into(),
        ),
    ]
}

#[cfg(test)]
#[path = "provider_activity_oauth/tests.rs"]
mod tests;

// Purpose: Decode Claude windows and evaluate Claude freshness and model-scoped exhaustion.
// Invariants: Clear expired windows in display copies and do not let a rolled-over window bypass error backoff.
// Outbound module/file tree:
// crates/jcode-base/src/usage/model.rs
// ├── crates/jcode-base/src/auth/account_store/display.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-base/src/usage/display.rs
// ├── crates/jcode-base/src/usage/model/openai.rs
// ├── external: chrono [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/usage/model.rs
// ├── crates/jcode-app-core/src/ambient/scheduler.rs
// ├── crates/jcode-base/src/auth/claude_grant_store_tests.rs
// ├── crates/jcode-base/src/auth/claude_refresh_transaction_part_1_tests.rs
// ├── crates/jcode-base/src/auth/claude_refresh_transaction_tests/aliases.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-base/src/usage/accessors.rs
// ├── crates/jcode-base/src/usage/account_fetch.rs
// ├── crates/jcode-base/src/usage/account_probes.rs
// ├── crates/jcode-base/src/usage/active.rs
// ├── crates/jcode-base/src/usage/anthropic_fetch.rs
// ├── crates/jcode-base/src/usage/anthropic_response.rs
// ├── crates/jcode-base/src/usage/cache.rs
// ├── crates/jcode-base/src/usage/cache/account_snapshot_tests.rs
// ├── crates/jcode-base/src/usage/cache_snapshot_tests.rs
// ├── crates/jcode-base/src/usage/claude_refresh_source_tests.rs
// ├── crates/jcode-base/src/usage/compatible_reports.rs
// ├── crates/jcode-base/src/usage/credential_cache_tests.rs
// ├── crates/jcode-base/src/usage/credential_keys.rs
// ├── crates/jcode-base/src/usage/disk_cache.rs
// ├── crates/jcode-base/src/usage/disk_cache/tests.rs
// ├── crates/jcode-base/src/usage/disk_cache/tests/deadlines.rs
// ├── crates/jcode-base/src/usage/disk_cache/transfer.rs
// ├── crates/jcode-base/src/usage/flight.rs
// ├── crates/jcode-base/src/usage/flight_tests.rs
// ├── crates/jcode-base/src/usage/key_quotas.rs
// ├── crates/jcode-base/src/usage/model_scoped_tests.rs
// ├── crates/jcode-base/src/usage/openai_helpers.rs
// ├── crates/jcode-base/src/usage/openai_reset.rs
// ├── crates/jcode-base/src/usage/openai_reset/automatic.rs
// ├── crates/jcode-base/src/usage/openai_reset/tests.rs
// ├── crates/jcode-base/src/usage/provider_fetch.rs
// ├── crates/jcode-base/src/usage/provider_quota_tests.rs
// ├── crates/jcode-base/src/usage/reports.rs
// ├── crates/jcode-base/src/usage/reset_hint_tests.rs
// ├── crates/jcode-base/src/usage/saved_accounts.rs
// ├── crates/jcode-base/src/usage/snapshots.rs
// ├── crates/jcode-base/src/usage/subscription_cases_1_tests.rs
// ├── crates/jcode-base/src/usage/tasks.rs
// ├── crates/jcode-base/src/usage/tests.rs
// ├── crates/jcode-base/src/usage/tests/account_credentials.rs
// ├── crates/jcode-base/src/usage/tests/accounts.rs
// ├── crates/jcode-base/src/usage/tests/windows.rs
// ├── crates/jcode-base/src/usage/tests_additional_tests.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_identity.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_sidebar_usage_tests.rs
// └── crates/jcode-tui/src/tui/app/tui_state_widget_usage.rs
use super::display::{reset_timestamp_passed, usage_reset_passed};
use super::{ANTHROPIC_CACHE_DURATION, ERROR_BACKOFF, RATE_LIMIT_BACKOFF};
use serde::Deserialize;
use std::time::Instant;

mod openai;
pub use openai::{OpenAIUsageData, OpenAIUsageWindow};

pub(super) use crate::auth::account_store::mask_email;

/// Normalize a provider-supplied reset timestamp to RFC3339. Values arrive as
/// RFC3339 strings or epoch numbers (seconds, or milliseconds when too large
/// for seconds); protobuf int64 fields JSON-encode as decimal strings, so
/// strings are tried as numbers first. Non-positive epochs mean "unknown".
pub(super) fn reset_timestamp_from_json_value(value: &serde_json::Value) -> Option<String> {
    let epoch = value
        .as_f64()
        .or_else(|| value.as_str().and_then(|s| s.trim().parse::<f64>().ok()));
    if let Some(epoch) = epoch {
        if !epoch.is_finite() || epoch <= 0.0 {
            return None;
        }
        let secs = if epoch > 1.0e12 {
            epoch / 1000.0
        } else {
            epoch
        };
        let dt = chrono::DateTime::from_timestamp(secs as i64, 0)?;
        return Some(dt.to_rfc3339());
    }
    value.as_str().map(|text| text.to_string())
}

pub(super) fn openai_provider_display_name(
    email: Option<&str>,
    account_count: usize,
    is_active: bool,
) -> String {
    let email_suffix = email
        .map(mask_email)
        .map(|masked| format!(" ({})", masked))
        .unwrap_or_default();

    if account_count <= 1 {
        format!("OpenAI (ChatGPT){}", email_suffix)
    } else {
        let active_marker = if is_active { " ✦" } else { "" };
        let name = crate::auth::account_store::masked_account_name(email);
        format!("OpenAI - {name}{active_marker}")
    }
}

/// Usage data from the API
#[derive(Debug, Clone, Default)]
pub struct UsageData {
    /// Five-hour window utilization (0.0-1.0)
    pub five_hour: f32,
    /// Five-hour reset time (ISO timestamp)
    pub five_hour_resets_at: Option<String>,
    /// Seven-day window utilization (0.0-1.0)
    pub seven_day: f32,
    /// Seven-day reset time (ISO timestamp)
    pub seven_day_resets_at: Option<String>,
    /// Seven-day Opus utilization (0.0-1.0)
    pub seven_day_opus: Option<f32>,
    /// Model-specific weekly windows returned by newer OAuth usage responses.
    pub model_scoped: Vec<ModelScopedUsageWindow>,
    /// Whether extra usage (long context, etc.) is enabled
    pub extra_usage_enabled: bool,
    /// Last fetch time
    pub fetched_at: Option<Instant>,
    /// Last successful provider fetch, retained when a later fetch fails.
    pub last_success_at: Option<Instant>,
    /// Earliest next Anthropic probe, independent of quota window resets.
    pub refresh_after: Option<Instant>,
    /// Last error (if any)
    pub last_error: Option<String>,
}

impl UsageData {
    /// Whether Anthropic reports an exhausted model-scoped weekly window for
    /// `model`. The API currently uses display names such as `Fable`, while
    /// callers use catalog ids such as `claude-fable-5`, so compare normalized
    /// model families rather than requiring the strings to be identical.
    pub fn model_scoped_exhausted(&self, model: &str) -> bool {
        if self.last_error.is_some() {
            return false;
        }
        let model = model.to_ascii_lowercase();
        self.model_scoped.iter().any(|window| {
            let scope = window.model_name.to_ascii_lowercase();
            window.utilization >= 0.99
                && !usage_reset_passed([window.resets_at.as_deref()])
                && ((model.contains("fable") && scope.contains("fable"))
                    || (model.contains("opus") && scope.contains("opus"))
                    || (model.contains("sonnet") && scope.contains("sonnet"))
                    || (model.contains("haiku") && scope.contains("haiku")))
        })
    }

    /// Check if data is stale and should be refreshed
    pub fn is_stale(&self) -> bool {
        if let Some(deadline) = self.refresh_after {
            return Instant::now() >= deadline;
        }
        // A last-good window can roll over while a failed probe is backing
        // off. Its old reset must not schedule another refresh every frame.
        // display_snapshot still clears rolled-over limits independently.
        if self.last_error.is_some() {
            let ttl = if self.is_rate_limited() {
                RATE_LIMIT_BACKOFF
            } else {
                ERROR_BACKOFF
            };
            return self.fetched_at.is_none_or(|at| at.elapsed() > ttl);
        }
        if usage_reset_passed([
            self.five_hour_resets_at.as_deref(),
            self.seven_day_resets_at.as_deref(),
        ]) || self
            .model_scoped
            .iter()
            .any(|window| usage_reset_passed([window.resets_at.as_deref()]))
        {
            return true;
        }

        self.fetched_at
            .is_none_or(|at| at.elapsed() > ANTHROPIC_CACHE_DURATION)
    }

    /// Check if the last error was a rate limit (429)
    fn is_rate_limited(&self) -> bool {
        self.last_error
            .as_ref()
            .map(|e| e.contains("429") || e.contains("rate limit") || e.contains("Rate limited"))
            .unwrap_or(false)
    }

    /// Format five-hour usage as percentage string
    pub fn five_hour_percent(&self) -> String {
        format!("{:.0}%", self.five_hour * 100.0)
    }

    /// Format seven-day usage as percentage string
    pub fn seven_day_percent(&self) -> String {
        format!("{:.0}%", self.seven_day * 100.0)
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ModelScopedUsageWindow {
    pub model_name: String,
    /// Utilization as a fraction in [0.0, 1.0].
    pub utilization: f32,
    pub resets_at: Option<String>,
}

/// API response structures
#[derive(Deserialize, Debug)]
pub(super) struct UsageResponse {
    /// Read reset eligibility with the quota response, never a second poll.
    pub juniper_tide: Option<serde_json::Value>,
    pub(super) five_hour: Option<UsageWindow>,
    pub(super) seven_day: Option<UsageWindow>,
    pub(super) seven_day_opus: Option<UsageWindow>,
    #[serde(default)]
    pub(super) limits: Vec<StructuredUsageLimit>,
    pub(super) extra_usage: Option<ExtraUsageResponse>,
}

#[derive(Deserialize, Debug)]
pub(super) struct StructuredUsageLimit {
    pub(super) kind: Option<String>,
    pub(super) percent: Option<f32>,
    pub(super) resets_at: Option<String>,
    pub(super) scope: Option<UsageLimitScope>,
}

#[derive(Deserialize, Debug)]
pub(super) struct UsageLimitScope {
    pub(super) model: Option<UsageLimitModel>,
}

#[derive(Deserialize, Debug)]
pub(super) struct UsageLimitModel {
    pub(super) display_name: Option<String>,
}

#[derive(Deserialize, Debug)]
pub(super) struct UsageWindow {
    pub(super) utilization: Option<f32>,
    pub(super) resets_at: Option<String>,
}

#[derive(Deserialize, Debug)]
pub(super) struct ExtraUsageResponse {
    pub(super) is_enabled: Option<bool>,
}

impl UsageData {
    /// Returns a display-safe snapshot that avoids showing pre-reset usage after a window rolled over.
    pub fn display_snapshot(&self) -> Self {
        let mut snapshot = self.clone();

        if reset_timestamp_passed(self.five_hour_resets_at.as_deref()) {
            snapshot.five_hour = 0.0;
            snapshot.five_hour_resets_at = None;
        }

        if reset_timestamp_passed(self.seven_day_resets_at.as_deref()) {
            snapshot.seven_day = 0.0;
            snapshot.seven_day_opus = None;
            snapshot.seven_day_resets_at = None;
        }

        snapshot
    }
}

// Purpose: Hold OpenAI and Codex usage windows and evaluate freshness, exhaustion and banked reset eligibility.
// Invariants: Clear expired windows and stale reset credits in display copies and require matching fresh credit evidence for resets.
// Outbound module/file tree:
// crates/jcode-base/src/usage/model/openai.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-base/src/usage/display.rs
// ├── crates/jcode-usage-types/src/lib.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/usage/model/openai.rs
// ├── crates/jcode-base/src/usage/model.rs
// ├── crates/jcode-tui/src/tui/ui_input/notification_area.rs
// ├── crates/jcode-tui/src/tui/ui_input/notification_tests.rs
// └── crates/jcode-tui/src/tui/ui_tests/basic/frame_flicker/notification_row.rs
use crate::usage::display::{reset_timestamp_passed, usage_reset_passed};
use crate::usage::{
    CACHE_DURATION, ERROR_BACKOFF, RATE_LIMIT_BACKOFF, TRANSPORT_ERROR_BACKOFF,
    TRANSPORT_ERROR_PREFIX,
};
use std::time::Instant;

/// Normalized OpenAI/Codex usage window info used by the TUI widget.
#[derive(Debug, Clone, Default)]
pub struct OpenAIUsageWindow {
    pub name: String,
    /// Utilization as a fraction in [0.0, 1.0].
    pub usage_ratio: f32,
    pub resets_at: Option<String>,
}

/// Cached OpenAI/Codex usage snapshot for info widgets.
#[derive(Debug, Clone, Default)]
pub struct OpenAIUsageData {
    pub additional_windows: Vec<OpenAIUsageWindow>,
    pub five_hour: Option<OpenAIUsageWindow>,
    pub seven_day: Option<OpenAIUsageWindow>,
    pub spark: Option<OpenAIUsageWindow>,
    pub hard_limit_reached: bool,
    pub openai_credits: Option<jcode_usage_types::OpenAiCredits>,
    pub openai_reset_credits: Option<jcode_usage_types::OpenAiResetCredits>,
    pub fetched_at: Option<Instant>,
    pub last_error: Option<String>,
}

impl OpenAIUsageData {
    /// Recommend a reset only with fresh, account-matched availability and an
    /// actually reached limit. The general `exhausted` heuristic's 99% threshold
    /// is useful for failover, but must not encourage spending a reset early.
    pub fn banked_reset_available_for_account(&self, account_label: Option<&str>) -> bool {
        if self.is_stale() || self.last_error.is_some() {
            return false;
        }
        let Some(credits) = &self.openai_reset_credits else {
            return false;
        };
        if credits.available_count == 0 || credits.account_label.as_deref() != account_label {
            return false;
        }
        // OpenAI can report rounded 100% usage while still allowing requests.
        // Conversely an enforced limit need not have a corresponding window.
        if let Some(allowed) = credits.ordinary_usage_allowed {
            return !allowed;
        }
        self.hard_limit_reached
            || [self.five_hour.as_ref(), self.seven_day.as_ref()]
                .into_iter()
                .flatten()
                .any(|window| window.usage_ratio >= 1.0)
    }

    pub fn age_ms(&self) -> Option<u128> {
        self.fetched_at.map(|t| t.elapsed().as_millis())
    }

    pub fn freshness_state(&self) -> &'static str {
        if self.fetched_at.is_none() {
            "unknown"
        } else if self.is_stale() {
            "stale"
        } else {
            "fresh"
        }
    }

    pub fn exhausted(&self) -> bool {
        if self.hard_limit_reached {
            return true;
        }

        if !self.has_limits() {
            return false;
        }

        let mut windows = [self.five_hour.as_ref(), self.seven_day.as_ref()]
            .into_iter()
            .flatten()
            .peekable();
        windows.peek().is_some() && windows.all(|window| window.usage_ratio >= 0.99)
    }

    pub fn diagnostic_fields(&self) -> String {
        let fmt_ratio = |window: Option<&OpenAIUsageWindow>| {
            window
                .map(|w| format!("{:.1}%", w.usage_ratio * 100.0))
                .unwrap_or_else(|| "unknown".to_string())
        };

        format!(
            "freshness={} age_ms={} exhausted={} hard_limit_reached={} has_limits={} five_hour={} seven_day={} spark={} last_error={}",
            self.freshness_state(),
            self.age_ms()
                .map(|age| age.to_string())
                .unwrap_or_else(|| "unknown".to_string()),
            self.exhausted(),
            self.hard_limit_reached,
            self.has_limits(),
            fmt_ratio(self.five_hour.as_ref()),
            fmt_ratio(self.seven_day.as_ref()),
            fmt_ratio(self.spark.as_ref()),
            self.last_error.as_deref().unwrap_or("none")
        )
    }

    pub fn is_stale(&self) -> bool {
        if usage_reset_passed([
            self.five_hour.as_ref().and_then(|w| w.resets_at.as_deref()),
            self.seven_day.as_ref().and_then(|w| w.resets_at.as_deref()),
            self.spark.as_ref().and_then(|w| w.resets_at.as_deref()),
        ]) || self
            .additional_windows
            .iter()
            .any(|window| usage_reset_passed([window.resets_at.as_deref()]))
        {
            return true;
        }

        match self.fetched_at {
            Some(t) => {
                let ttl = if self.is_rate_limited() {
                    RATE_LIMIT_BACKOFF
                } else if self.is_transport_error() {
                    TRANSPORT_ERROR_BACKOFF
                } else if self.last_error.is_some() {
                    ERROR_BACKOFF
                } else {
                    CACHE_DURATION
                };
                t.elapsed() > ttl
            }
            None => true,
        }
    }

    fn is_rate_limited(&self) -> bool {
        self.last_error
            .as_ref()
            .map(|e| e.contains("429") || e.contains("rate limit") || e.contains("Rate limited"))
            .unwrap_or(false)
    }

    /// The request never received an HTTP response (DNS, connect, TLS, reset).
    pub(crate) fn is_transport_error(&self) -> bool {
        self.last_error
            .as_deref()
            .is_some_and(|e| e.starts_with(TRANSPORT_ERROR_PREFIX))
    }

    pub fn has_limits(&self) -> bool {
        self.five_hour.is_some()
            || self.seven_day.is_some()
            || self.spark.is_some()
            || !self.additional_windows.is_empty()
    }

    /// True only when this snapshot positively shows ordinary usage is open
    /// again: fetched without error, no hard limit, and either the explicit
    /// `allowed` flag or every reported window clearly below its limit. Used
    /// to drop a usage-limit mark after an early reset, so it must never
    /// guess "available" from missing data.
    pub fn confirms_usage_available(&self) -> bool {
        if self.fetched_at.is_none() || self.last_error.is_some() || self.hard_limit_reached {
            return false;
        }
        if let Some(allowed) = self
            .openai_reset_credits
            .as_ref()
            .and_then(|credits| credits.ordinary_usage_allowed)
        {
            return allowed;
        }
        self.has_limits()
            && [
                self.five_hour.as_ref(),
                self.seven_day.as_ref(),
                self.spark.as_ref(),
            ]
            .into_iter()
            .flatten()
            .all(|window| window.usage_ratio < 0.99)
    }
}

impl OpenAIUsageData {
    /// Returns a display-safe snapshot that avoids showing pre-reset exhaustion after a window rolled over.
    pub fn display_snapshot(&self) -> Self {
        let mut snapshot = self.clone();
        let mut cleared_any_window = false;
        snapshot
            .additional_windows
            .retain(|window| !reset_timestamp_passed(window.resets_at.as_deref()));

        if let Some(window) = snapshot.five_hour.as_mut()
            && reset_timestamp_passed(window.resets_at.as_deref())
        {
            window.usage_ratio = 0.0;
            window.resets_at = None;
            cleared_any_window = true;
        }

        if let Some(window) = snapshot.seven_day.as_mut()
            && reset_timestamp_passed(window.resets_at.as_deref())
        {
            window.usage_ratio = 0.0;
            window.resets_at = None;
            cleared_any_window = true;
        }

        if let Some(window) = snapshot.spark.as_mut()
            && reset_timestamp_passed(window.resets_at.as_deref())
        {
            window.usage_ratio = 0.0;
            window.resets_at = None;
            cleared_any_window = true;
        }

        if cleared_any_window {
            snapshot.hard_limit_reached = false;
            // The old server `allowed` flag is no longer authoritative after
            // rollover. Wait for the existing usage refresh before suggesting
            // an irreversible banked reset.
            snapshot.openai_reset_credits = None;
        }

        snapshot
    }
}

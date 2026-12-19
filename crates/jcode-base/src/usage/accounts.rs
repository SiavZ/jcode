// Purpose: Describe quota snapshots, account alternatives and retry timestamps.
// Invariants: Exclude failed candidates from preference ranking and parse only valid retry deadlines.
// Outbound module/file tree:
// crates/jcode-base/src/usage/accounts.rs
// ├── crates/jcode-base/src/usage/display.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── external: chrono [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/usage/accounts.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-base/src/usage/account_fetch.rs
// ├── crates/jcode-base/src/usage/account_probes.rs
// ├── crates/jcode-base/src/usage/anthropic_response.rs
// ├── crates/jcode-base/src/usage/banked.rs
// ├── crates/jcode-base/src/usage/cache.rs
// ├── crates/jcode-base/src/usage/cache/account_snapshot_tests.rs
// ├── crates/jcode-base/src/usage/cache_snapshot_tests.rs
// ├── crates/jcode-base/src/usage/credential_cache_tests.rs
// ├── crates/jcode-base/src/usage/remote_accounts.rs
// ├── crates/jcode-base/src/usage/saved_accounts.rs
// ├── crates/jcode-base/src/usage/snapshots.rs
// └── crates/jcode-base/src/usage/tests/accounts.rs
use super::format_reset_time;
use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MultiAccountProviderKind {
    Anthropic,
    OpenAI,
}

impl MultiAccountProviderKind {
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Anthropic => "Anthropic",
            Self::OpenAI => "OpenAI",
        }
    }

    pub fn switch_command(self, label: &str) -> String {
        match self {
            Self::Anthropic => format!("/accounts switch {}", label),
            Self::OpenAI => format!("/accounts openai switch {}", label),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AccountUsageSnapshot {
    pub additional_windows: Vec<jcode_protocol::AccountUsageWindow>,
    pub label: String,
    pub email: Option<String>,
    pub exhausted: bool,
    pub primary_label: Option<String>,
    pub five_hour_ratio: Option<f32>,
    pub secondary_label: Option<String>,
    pub seven_day_ratio: Option<f32>,
    pub five_hour_resets_at: Option<String>,
    pub seven_day_resets_at: Option<String>,
    /// First available reset retained for compact account summaries.
    pub resets_at: Option<String>,
    pub error: Option<String>,
}

impl AccountUsageSnapshot {
    pub fn summary(&self) -> String {
        if let Some(error) = &self.error {
            return error.clone();
        }

        let mut parts = Vec::new();
        if let Some(ratio) = self.five_hour_ratio {
            parts.push(format!(
                "{} {:.0}%",
                self.primary_label.as_deref().unwrap_or("primary"),
                ratio * 100.0
            ));
        }
        if let Some(ratio) = self.seven_day_ratio {
            parts.push(format!(
                "{} {:.0}%",
                self.secondary_label.as_deref().unwrap_or("secondary"),
                ratio * 100.0
            ));
        }
        for window in &self.additional_windows {
            parts.push(format!(
                "{} {:.0}%",
                window.label,
                window.usage_ratio * 100.0
            ));
        }
        if let Some(reset) = &self.resets_at {
            parts.push(format!("resets {}", format_reset_time(reset)));
        }

        if parts.is_empty() {
            "limits unknown".to_string()
        } else {
            parts.join(", ")
        }
    }

    fn preference_score(&self) -> f32 {
        if self.error.is_some() {
            return f32::INFINITY;
        }
        self.five_hour_ratio
            .unwrap_or(0.0)
            .max(self.seven_day_ratio.unwrap_or(0.0))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AccountUsageProbe {
    pub provider: MultiAccountProviderKind,
    pub current_label: String,
    pub accounts: Vec<AccountUsageSnapshot>,
}

impl AccountUsageProbe {
    pub fn current_account(&self) -> Option<&AccountUsageSnapshot> {
        self.accounts
            .iter()
            .find(|account| account.label == self.current_label)
    }

    pub fn current_exhausted(&self) -> bool {
        self.current_account()
            .map(|account| account.exhausted)
            .unwrap_or(false)
    }

    pub fn has_multiple_accounts(&self) -> bool {
        self.accounts.len() > 1
    }

    pub fn best_available_alternative(&self) -> Option<&AccountUsageSnapshot> {
        if !self.current_exhausted() {
            return None;
        }

        self.accounts
            .iter()
            .filter(|account| account.label != self.current_label)
            .filter(|account| !account.exhausted && account.error.is_none())
            .min_by(|a, b| a.preference_score().total_cmp(&b.preference_score()))
    }

    pub fn all_accounts_exhausted(&self) -> bool {
        self.has_multiple_accounts()
            && self
                .accounts
                .iter()
                .filter(|account| account.error.is_none())
                .all(|account| account.exhausted)
    }

    pub fn switch_guidance(&self) -> Option<String> {
        let alternative = self.best_available_alternative()?;
        Some(format!(
            "Another {} account has headroom: `{}` ({}). Use `{}`.",
            self.provider.display_name(),
            alternative.label,
            alternative.summary(),
            self.provider.switch_command(&alternative.label)
        ))
    }
}

const RETRY_AT_MARKER: &str = "retry at ";

/// Annotate a usage fetch error with when the next probe is allowed, so
/// throttled accounts can show a countdown instead of a bare failure.
pub fn usage_error_with_retry(error: Option<String>, retry: Option<Instant>) -> Option<String> {
    let error = error?;
    let Some(retry) = retry else {
        return Some(error);
    };
    if error.contains(RETRY_AT_MARKER) {
        return Some(error);
    }
    let wait = retry.saturating_duration_since(Instant::now());
    let Ok(wait) = chrono::Duration::from_std(wait) else {
        return Some(error);
    };
    let Some(at) = chrono::Utc::now().checked_add_signed(wait) else {
        return Some(error);
    };
    Some(format!(
        "{error} ({RETRY_AT_MARKER}{})",
        at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
    ))
}

/// RFC3339 retry time embedded by [`usage_error_with_retry`].
pub fn usage_error_retry_at(error: &str) -> Option<&str> {
    let start = error.find(RETRY_AT_MARKER)? + RETRY_AT_MARKER.len();
    let rest = &error[start..];
    let end = rest.find(')').unwrap_or(rest.len());
    let at = &rest[..end];
    chrono::DateTime::parse_from_rfc3339(at)
        .is_ok()
        .then_some(at)
}

#[cfg(test)]
mod retry_hint_tests {
    use super::*;

    #[test]
    fn retry_hint_roundtrips() {
        let error = usage_error_with_retry(
            Some("HTTP 429".into()),
            Instant::now().checked_add(std::time::Duration::from_secs(3000)),
        )
        .unwrap();
        let at = usage_error_retry_at(&error).unwrap();
        let at = chrono::DateTime::parse_from_rfc3339(at).unwrap();
        let secs = at.signed_duration_since(chrono::Utc::now()).num_seconds();
        assert!((2990..=3001).contains(&secs), "{secs}");
        assert!(usage_error_retry_at("HTTP 429").is_none());
        assert!(usage_error_retry_at("HTTP 429 (retry at invalid)").is_none());
        assert_eq!(
            usage_error_with_retry(Some("x".into()), None).as_deref(),
            Some("x")
        );
    }

    #[test]
    fn malformed_retry_hints_are_not_deadlines() {
        for error in [
            "HTTP 429 (retry at invalid)",
            "retry at ",
            "retry at 2026-99-99",
        ] {
            assert!(usage_error_retry_at(error).is_none(), "{error}");
        }
        assert!(usage_error_with_retry(None, Some(Instant::now())).is_none());
        let annotated = "HTTP 429 (retry at 2026-11-10T12:00:00Z)";
        assert_eq!(
            usage_error_with_retry(Some(annotated.into()), Some(Instant::now())).as_deref(),
            Some(annotated)
        );
    }
}

// Purpose: Attach activity timestamps and OAuth totals to fresh or cached provider reports.
// Invariants: Replace prior local details by source key without waiting for quota expiry.
// Outbound module/file tree:
// crates/jcode-base/src/usage/local_activity.rs
// ├── crates/jcode-base/src/provider_activity.rs
// ├── crates/jcode-base/src/provider_activity_oauth.rs
// ├── crates/jcode-base/src/usage/local_activity/tests.rs
// └── crates/jcode-usage-types/src/lib.rs
// Inbound consuming file tree:
// crates/jcode-base/src/usage/local_activity.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-base/src/usage/antigravity.rs
// ├── crates/jcode-base/src/usage/api_keys.rs
// ├── crates/jcode-base/src/usage/claude_code.rs
// ├── crates/jcode-base/src/usage/local_activity/tests.rs
// ├── crates/jcode-base/src/usage/reports.rs
// ├── crates/jcode-base/src/usage/saved_accounts.rs
// ├── crates/jcode-base/src/usage/tasks.rs
// ├── crates/jcode-base/src/usage/tests/accounts.rs
// └── crates/jcode-base/src/usage/tests/subscriptions.rs
//! Local usage must not inherit the quota endpoint's polling/backoff TTL.
use super::*;
use crate::provider_activity::{self, ProviderActivityStore, ProviderSpend};

const SPEND_LABEL: &str = "Local spend (this machine)";

/// Activity details stay useful when an unrelated quota probe failed.
pub fn is_local_usage_detail(key: &str) -> bool {
    matches!(
        key,
        "Today" | "Lifetime" | "Tracking" | "Last used" | SPEND_LABEL
    )
}

/// None means an unreadable ledger, not a new account with zero spend.
pub(super) struct Snapshot(Option<ProviderActivityStore>);

impl Snapshot {
    pub(super) fn read() -> Self {
        Self(provider_activity::activity_snapshot_or_warn())
    }

    pub(super) fn used_before(&self, key: &str) -> bool {
        self.0
            .as_ref()
            .and_then(|store| store.entries.get(key))
            .is_some_and(|entry| entry.last_used_unix_secs.is_some() || entry.spend.is_some())
    }

    pub(super) fn attach(&self, report: &mut ProviderUsage) {
        // Two different profiles or logins may have identical display names.
        let Some(source_key) = report.oauth_source_key.as_deref() else {
            return;
        };
        let entry = self
            .0
            .as_ref()
            .and_then(|store| store.entries.get(source_key));
        report
            .extra_info
            .retain(|(key, _)| key != SPEND_LABEL && key != "Last used");
        report.last_used_unix_secs = entry.and_then(|entry| entry.last_used_unix_secs);

        let oauth_details = source_key
            .strip_prefix("openai:oauth:")
            .map(provider_activity::openai_oauth_usage_summary)
            .or_else(|| {
                source_key
                    .strip_prefix("claude:oauth:")
                    .map(provider_activity::anthropic_oauth_usage_summary)
            });
        if let Some(details) = oauth_details {
            // A failed summary omits the tracking description. Do not keep an
            // old one when replacing this login's local activity rows.
            report.extra_info.retain(|(key, _)| {
                key != "Tracking" && !details.iter().any(|(local, _)| key == local)
            });
            report.extra_info.extend(details);
        } else if metered(source_key, &report.limits) {
            if let Some(spend) = entry.and_then(|entry| entry.spend.as_ref()) {
                report
                    .extra_info
                    .push((SPEND_LABEL.into(), format_spend(spend)));
            } else if self.0.is_none() {
                report
                    .extra_info
                    .push((SPEND_LABEL.into(), "Unavailable (unreadable ledger)".into()));
            }
        }
        if let Some(used) = report.last_used_unix_secs {
            report.extra_info.push((
                "Last used".into(),
                provider_activity::format_relative_age(used),
            ));
        }
    }

    pub(super) fn refresh(&self, reports: &mut Vec<ProviderUsage>) {
        for report in reports.iter_mut() {
            self.attach(report);
        }
        // A key may have been used for the first time after the last probe.
        // Such cards are projections, never persisted in the quota cache.
        if let Some(store) = &self.0 {
            for (source_key, entry) in &store.entries {
                if source_key.contains(":oauth:")
                    || reports
                        .iter()
                        .any(|report| report.oauth_source_key.as_ref() == Some(source_key))
                    || ((entry.spend.is_none() || !metered(source_key, &[]))
                        && activity_source_has_dedicated_report(source_key))
                {
                    continue;
                }
                let mut report = ProviderUsage {
                    provider_name: provider_activity::display_name_for_source_key(source_key),
                    oauth_source_key: Some(source_key.clone()),
                    ..Default::default()
                };
                if source_key == "jcode" {
                    report.extra_info.push((
                        "Inference balance".into(),
                        "Unavailable: no Jcode account credential configured. Use /login jcode to load your remaining allowance.".into(),
                    ));
                }
                self.attach(&mut report);
                reports.push(report);
            }
        }
        sort_reports_most_recent_first(reports);
    }
}

/// A plan's API-equivalent value is not its metered spend. Z.ai exposes
/// quota windows only for Coding Plan keys, not its pay-as-you-go keys.
fn metered(source_key: &str, limits: &[UsageLimit]) -> bool {
    if source_key
        .strip_prefix("openai-compatible:")
        .is_some_and(provider_activity::subscription_profile)
    {
        return false;
    }
    match source_key {
        "jcode" | "antigravity" | "copilot" | "claude-code" => false,
        // Claude Code instances run on a subscription, never metered API spend.
        key if key.starts_with("claude-code:") => false,
        "openai-compatible:zai" | "cursor" => limits.is_empty(),
        _ => !source_key.contains(":oauth:"),
    }
}

fn window_cost(usd: f64, unpriced: u64) -> String {
    if usd == 0.0 && unpriced > 0 {
        return format!("cost unknown ({unpriced} unpriced)");
    }
    let amount = if usd > 0.0 && usd < 0.01 {
        "<$0.01".into()
    } else {
        format!("${usd:.2}")
    };
    if unpriced == 0 {
        amount
    } else {
        format!("{amount} + unknown cost ({unpriced} unpriced)")
    }
}

fn format_spend(spend: &ProviderSpend) -> String {
    format!(
        "{} today · {} this month · {} all-time (est.)",
        window_cost(spend.day_usd, spend.day_unpriced_requests),
        window_cost(spend.month_usd, spend.month_unpriced_requests),
        window_cost(spend.all_time_usd, spend.all_time_unpriced_requests),
    )
}

#[cfg(test)]
mod tests;

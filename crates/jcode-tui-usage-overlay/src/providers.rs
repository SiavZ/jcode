// Purpose: Convert provider reports and refresh progress into status, aligned usage bars, reset labels and details.
// Invariants: Give errors and hard limits precedence over percentage thresholds and preserve unparseable reset timestamps.
// Outbound module/file tree:
// crates/jcode-tui-usage-overlay/src/providers.rs
// ├── crates/jcode-tui-usage-overlay/src/lib.rs
// ├── crates/jcode-usage-types/src/lib.rs
// └── external: chrono [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-usage-overlay/src/providers.rs
// └── crates/jcode-tui-usage-overlay/src/lib.rs
use super::*;

impl UsageOverlay {
    pub fn from_progress(progress: &jcode_usage_types::ProviderUsageProgress) -> Self {
        Self::from_provider_reports(
            &progress.results,
            !progress.done,
            progress.completed,
            progress.total,
            progress.from_cache,
        )
    }

    pub fn from_provider_reports(
        reports: &[jcode_usage_types::ProviderUsage],
        refreshing: bool,
        completed: usize,
        total: usize,
        from_cache: bool,
    ) -> Self {
        let mut items: Vec<UsageOverlayItem> = reports.iter().map(provider_item).collect();

        if refreshing {
            let subtitle = if total > 0 {
                format!("Refreshing providers ({}/{})", completed.min(total), total)
            } else if from_cache {
                "Showing cached usage while refreshing providers".to_string()
            } else {
                "Fetching usage limits from connected providers".to_string()
            };
            items.push(UsageOverlayItem::new(
                "refreshing",
                "Refreshing usage",
                subtitle,
                UsageOverlayStatus::Loading,
                vec![
                    "## Live refresh".to_string(),
                    if from_cache {
                        "• Cached results are visible immediately.".to_string()
                    } else {
                        "• Waiting for provider responses.".to_string()
                    },
                    if total > 0 {
                        format!(
                            "• Completed {}/{} provider checks.",
                            completed.min(total),
                            total
                        )
                    } else {
                        "• Discovering connected providers.".to_string()
                    },
                    "• This panel updates as each provider returns.".to_string(),
                ],
            ));
        } else if items.is_empty() {
            items.push(UsageOverlayItem::new(
                "no-providers",
                "No connected providers",
                "Connect Claude or OpenAI OAuth to show usage limits",
                UsageOverlayStatus::Info,
                vec![
                    "## No usage sources found".to_string(),
                    "• No providers with OAuth credentials were found.".to_string(),
                    "• Use `/login claude` or `/login openai` to connect a provider.".to_string(),
                    "• Then run `/usage` again.".to_string(),
                ],
            ));
        }

        let mut summary = UsageOverlaySummary {
            provider_count: reports.len(),
            session_visible: false,
            ..UsageOverlaySummary::default()
        };
        for report in reports {
            match provider_status(report) {
                UsageOverlayStatus::Warning => summary.warning_count += 1,
                UsageOverlayStatus::Critical => summary.critical_count += 1,
                UsageOverlayStatus::Error => summary.error_count += 1,
                _ => {}
            }
        }

        let title = if refreshing {
            " Usage · refreshing "
        } else {
            " Usage "
        };
        Self::new(title, items, summary)
    }
}

fn provider_item(report: &jcode_usage_types::ProviderUsage) -> UsageOverlayItem {
    let status = provider_status(report);
    let subtitle = provider_subtitle(report);
    UsageOverlayItem::new(
        report.provider_name.clone(),
        report.provider_name.clone(),
        subtitle,
        status,
        provider_detail_lines(report),
    )
}

fn provider_status(report: &jcode_usage_types::ProviderUsage) -> UsageOverlayStatus {
    if report.error.is_some() {
        return UsageOverlayStatus::Error;
    }
    if report.hard_limit_reached {
        return UsageOverlayStatus::Critical;
    }
    let max_percent = report
        .limits
        .iter()
        .map(|limit| limit.usage_percent)
        .fold(0.0_f32, f32::max);
    if max_percent >= 90.0 {
        UsageOverlayStatus::Critical
    } else if max_percent >= 70.0 {
        UsageOverlayStatus::Warning
    } else if report.limits.is_empty() && report.extra_info.is_empty() {
        UsageOverlayStatus::Info
    } else {
        UsageOverlayStatus::Good
    }
}

fn provider_subtitle(report: &jcode_usage_types::ProviderUsage) -> String {
    if let Some(error) = &report.error {
        return truncate_with_ellipsis(error, 72);
    }
    if report.hard_limit_reached {
        return if report.openai_credits.is_some() {
            "Included limit reached"
        } else {
            "Hard limit reached"
        }
        .to_string();
    }
    let mut parts = Vec::new();
    if let Some(limit) = report
        .limits
        .iter()
        .max_by(|a, b| a.usage_percent.total_cmp(&b.usage_percent))
    {
        let mut part = format!(
            "{} {:.0}% used",
            limit.name,
            limit.usage_percent.clamp(0.0, 999.0)
        );
        if let Some(reset) = limit.resets_at.as_deref() {
            part.push_str(&format!(" · resets in {}", format_reset_time(reset)));
        }
        parts.push(part);
    }
    if let Some(credits) = &report.openai_credits {
        parts.push(format!("{}: {}", credits.label(), credits.display_value()));
    } else if let Some((key, value)) = report.extra_info.first() {
        parts.push(format!("{}: {}", key, value));
    }
    if parts.is_empty() {
        "No usage data available".to_string()
    } else {
        truncate_with_ellipsis(&parts.join(" · "), 96)
    }
}

fn parse_reset_timestamp(timestamp: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    if let Ok(reset) = chrono::DateTime::parse_from_rfc3339(timestamp) {
        Some(reset.with_timezone(&chrono::Utc))
    } else if let Ok(reset) =
        chrono::NaiveDateTime::parse_from_str(timestamp, "%Y-%m-%dT%H:%M:%S%.fZ")
    {
        Some(reset.and_utc())
    } else {
        None
    }
}

pub fn format_reset_time(timestamp: &str) -> String {
    if let Some(reset) = parse_reset_timestamp(timestamp) {
        let duration = reset.signed_duration_since(chrono::Utc::now());
        if duration.num_seconds() <= 0 {
            return "now".to_string();
        }
        if duration.num_seconds() < 60 {
            return "1m".to_string();
        }
        let days = duration.num_days();
        let hours = duration.num_hours() % 24;
        let minutes = duration.num_minutes() % 60;
        if days > 0 {
            if hours > 0 {
                format!("{}d {}h", days, hours)
            } else if minutes > 0 {
                format!("{}d {}m", days, minutes)
            } else {
                format!("{}d", days)
            }
        } else if hours > 0 {
            format!("{}h {}m", hours, minutes)
        } else {
            format!("{}m", minutes)
        }
    } else {
        timestamp.to_string()
    }
}

pub fn format_usage_bar(percent: f32, width: usize) -> String {
    let filled = ((percent / 100.0) * width as f32).round() as usize;
    let filled = filled.min(width);
    let empty = width.saturating_sub(filled);
    let bar: String = "█".repeat(filled) + &"░".repeat(empty);
    // Right-align the number so the `%` (and any "· resets" suffix) lines up
    // across rows with different percentages.
    format!("{} {:>3.0}%", bar, percent)
}

pub(super) fn provider_detail_lines(report: &jcode_usage_types::ProviderUsage) -> Vec<String> {
    let mut lines = Vec::new();
    lines.push("## Status".to_string());
    if let Some(error) = &report.error {
        lines.push(format!("• Error: {}", error));
        lines.push("".to_string());
        lines.push("## Next steps".to_string());
        lines.push(
            "• Re-run `/usage` to retry after credentials or network issues are fixed.".to_string(),
        );
        if report.provider_name.to_lowercase().contains("openai") {
            lines.push("• Use `/login openai` if the token needs refreshing.".to_string());
        } else if report.provider_name.to_lowercase().contains("anthropic")
            || report.provider_name.to_lowercase().contains("claude")
        {
            lines.push("• Use `/login claude` if the token needs refreshing.".to_string());
        }
        return lines;
    }

    lines.push(format!("• {}", provider_status(report).label()));
    if report.hard_limit_reached {
        lines.push(format!("• {}.", provider_subtitle(report)));
    }

    if !report.limits.is_empty() {
        lines.push("".to_string());
        lines.push("## Limits".to_string());
        let name_width = report
            .limits
            .iter()
            .map(|limit| limit.name.chars().count())
            .max()
            .unwrap_or(0);
        for limit in &report.limits {
            let mut line = format!(
                "• {:<width$} {}",
                limit.name,
                format_usage_bar(limit.usage_percent, 18),
                width = name_width
            );
            if let Some(timestamp) = &limit.resets_at {
                line.push_str(" · resets in ");
                line.push_str(&format_reset_time(timestamp));
            }
            lines.push(line);
        }
    }

    if !report.extra_info.is_empty() || report.openai_credits.is_some() {
        lines.push("".to_string());
        lines.push("## Details".to_string());
        if let Some(credits) = &report.openai_credits {
            lines.push(format!(
                "• {}: {}",
                credits.label(),
                credits.display_value()
            ));
        }
        for (key, value) in &report.extra_info {
            lines.push(format!("• {}: {}", key, value));
        }
    }

    if report.limits.is_empty() && report.extra_info.is_empty() && report.openai_credits.is_none() {
        lines.push("• No usage data available from this provider.".to_string());
    }

    lines
}

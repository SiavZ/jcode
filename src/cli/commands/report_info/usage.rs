// Purpose: Print usage limits and credits for every provider account.
// Invariants: Unknown reset counts stay distinct from a confirmed zero.
// Outbound module/file tree:
// src/cli/commands/report_info/usage.rs
// ├── crates/jcode-base/src/usage.rs
// ├── external: anyhow [runtime]
// ├── external: serde [runtime]
// └── external: serde_json [runtime]
use anyhow::Result;
use serde::Serialize;

#[derive(Debug, Serialize)]
pub(super) struct UsageLimitReport {
    pub(super) name: String,
    pub(super) usage_percent: f32,
    pub(super) resets_at: Option<String>,
    pub(super) reset_in: Option<String>,
}

/// A banked usage reset a client can offer for this login. Read-only facts:
/// redeeming always needs a separate, explicitly confirmed request.
#[derive(Debug, Serialize, PartialEq)]
pub(super) struct UsageBankedResetReport {
    /// `openai` (Codex banked resets) or `claude` (session-limit resets).
    pub(super) provider: &'static str,
    /// Login label the reset is pinned to. `None` is the default login.
    pub(super) account_label: Option<String>,
    /// Resets that can be redeemed now.
    pub(super) available_count: u64,
    /// OpenAI: the limit is actually enforced, so redeeming is useful now.
    /// Claude: always true, since the offer only exists at the session wall.
    pub(super) limit_reached: bool,
    /// RFC3339 time the next reset becomes available when none is available.
    pub(super) next_available_at: Option<String>,
}

#[derive(Debug, Serialize)]
pub(super) struct UsageProviderReport {
    pub(super) provider_name: String,
    pub(super) limits: Vec<UsageLimitReport>,
    pub(super) extra_info: Vec<(String, String)>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) banked_reset: Option<UsageBankedResetReport>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) openai_credits: Option<crate::usage::OpenAiCredits>,
    pub(super) error: Option<String>,
}

#[derive(Debug, Serialize)]
struct UsageReport {
    providers: Vec<UsageProviderReport>,
}

pub(in crate::cli::commands) async fn run_usage_command(emit_json: bool) -> Result<()> {
    let providers = crate::usage::fetch_all_provider_usage().await;

    let report = UsageReport {
        providers: providers.iter().map(usage_provider_report).collect(),
    };

    if emit_json {
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }

    if report.providers.is_empty() {
        println!("No connected providers");
        println!();
        println!("Next steps:");
        println!("- Use `jcode login --provider claude` to connect Claude OAuth.");
        println!("- Use `jcode login --provider openai` to connect ChatGPT / Codex OAuth.");
        return Ok(());
    }

    // One width for every provider section so bars align across them.
    let name_width = report
        .providers
        .iter()
        .flat_map(|provider| provider.limits.iter())
        .map(|limit| limit.name.chars().count())
        .max()
        .unwrap_or(0);

    for (idx, provider) in report.providers.iter().enumerate() {
        if idx > 0 {
            println!();
        }

        println!("{}", provider.provider_name);
        println!("{}", "-".repeat(provider.provider_name.chars().count()));

        if let Some(error) = &provider.error {
            println!("error: {}", error);
            for (key, value) in &provider.extra_info {
                println!("{key}: {value}");
            }
            continue;
        }

        if provider.limits.is_empty()
            && provider.extra_info.is_empty()
            && provider.openai_credits.is_none()
        {
            println!("No usage data available.");
            continue;
        }

        for limit in &provider.limits {
            match limit.reset_in.as_deref() {
                Some(reset_in) => println!(
                    "{:<width$}: {} (resets in {})",
                    limit.name,
                    crate::usage::format_usage_bar(limit.usage_percent, 15),
                    reset_in,
                    width = name_width
                ),
                None => println!(
                    "{:<width$}: {}",
                    limit.name,
                    crate::usage::format_usage_bar(limit.usage_percent, 15),
                    width = name_width
                ),
            }
        }

        if !provider.extra_info.is_empty() || provider.openai_credits.is_some() {
            if !provider.limits.is_empty() {
                println!();
            }
            if let Some(credits) = &provider.openai_credits {
                println!("{}: {}", credits.label(), credits.display_value());
            }
            for (key, value) in &provider.extra_info {
                println!("{}: {}", key, value);
            }
        }
    }

    Ok(())
}

pub(super) fn usage_provider_report(provider: &crate::usage::ProviderUsage) -> UsageProviderReport {
    // A failed quota probe may carry stale provider details. Filter them here
    // so JSON and text both keep only the independent local activity rows.
    let failed = provider.error.is_some();
    let limits: &[_] = if failed { &[] } else { &provider.limits };
    UsageProviderReport {
        provider_name: provider.provider_name.clone(),
        limits: limits
            .iter()
            .map(|limit| UsageLimitReport {
                name: limit.name.clone(),
                usage_percent: limit.usage_percent,
                resets_at: limit.resets_at.clone(),
                reset_in: limit
                    .resets_at
                    .as_deref()
                    .map(crate::usage::format_reset_time),
            })
            .collect(),
        extra_info: provider
            .extra_info
            .iter()
            .filter(|(key, _)| !failed || crate::usage::is_local_usage_detail(key))
            .cloned()
            .collect(),
        banked_reset: banked_reset_report(provider),
        openai_credits: if failed {
            None
        } else {
            provider.openai_credits.clone()
        },
        error: provider.error.clone(),
    }
}

pub(super) fn banked_reset_report(
    provider: &crate::usage::ProviderUsage,
) -> Option<UsageBankedResetReport> {
    if provider.error.is_some() {
        return None;
    }
    if let Some(credits) = &provider.openai_reset_credits {
        let limit_reached = match credits.ordinary_usage_allowed {
            Some(allowed) => !allowed,
            None => {
                provider.hard_limit_reached
                    || provider
                        .limits
                        .iter()
                        .any(|limit| limit.usage_percent >= 100.0)
            }
        };
        return Some(UsageBankedResetReport {
            provider: "openai",
            account_label: credits.account_label.clone(),
            available_count: credits.available_count,
            limit_reached,
            next_available_at: None,
        });
    }
    provider
        .anthropic_limit_reset
        .as_ref()
        .map(|offer| UsageBankedResetReport {
            provider: "claude",
            account_label: offer.account_label.clone(),
            available_count: u64::from(offer.available),
            limit_reached: provider
                .limits
                .iter()
                .any(|limit| limit.name == "5-hour window" && limit.usage_percent >= 100.0),
            next_available_at: offer.next_available_at.clone(),
        })
}

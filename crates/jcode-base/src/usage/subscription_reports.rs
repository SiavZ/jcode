// Purpose: Build Copilot and hosted Jcode reports from service quota and billing responses.
// Invariants: Distinguish unknown spending caps from exhausted ones and retain allowance warnings.
// Outbound module/file tree:
// crates/jcode-base/src/usage/subscription_reports.rs
// ├── crates/jcode-base/src/auth/copilot.rs
// ├── crates/jcode-base/src/copilot_usage.rs
// ├── crates/jcode-base/src/subscription_api.rs
// ├── crates/jcode-base/src/subscription_catalog.rs
// ├── crates/jcode-base/src/usage/display.rs
// ├── crates/jcode-base/src/usage/provider_fetch.rs
// ├── crates/jcode-provider-core/src/lib_http_client.rs
// ├── crates/jcode-usage-types/src/lib.rs
// ├── external: GitHub Copilot API [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/usage/subscription_reports.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-base/src/usage/tasks.rs
// └── crates/jcode-base/src/usage/tests/subscriptions.rs
use super::*;

pub(super) async fn fetch_copilot_usage_report() -> Option<ProviderUsage> {
    if !auth::copilot::has_copilot_credentials() {
        return None;
    }

    let Ok(github_token) = auth::copilot::load_github_token() else {
        return None;
    };
    let endpoints = match auth::copilot::CopilotEndpoints::load() {
        Ok(endpoints) => endpoints,
        Err(error) => {
            return Some(ProviderUsage {
                provider_name: "Copilot".to_string(),
                error: Some(error.to_string()),
                ..Default::default()
            });
        }
    };

    let mut limits = Vec::new();
    let mut extra_info = Vec::new();

    // Fetch plan/quota info from the token endpoint
    let client = crate::provider::shared_http_client();
    let api_result = client
        .get(&endpoints.token_url)
        .header("Authorization", format!("token {}", github_token))
        .header("User-Agent", auth::copilot::EDITOR_VERSION)
        .header("Editor-Version", auth::copilot::EDITOR_VERSION)
        .header(
            "Editor-Plugin-Version",
            auth::copilot::EDITOR_PLUGIN_VERSION,
        )
        .header("Accept", "application/json")
        .send()
        .await;

    if let Ok(resp) = api_result
        && resp.status().is_success()
        && let Ok(json) = resp.json::<serde_json::Value>().await
    {
        if let Some(sku) = json.get("sku").and_then(|v| v.as_str()) {
            extra_info.push(("Plan".to_string(), sku.to_string()));
        }

        let reset_date = json
            .get("limited_user_reset_date")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());

        if let Some(quotas) = json.get("limited_user_quotas").and_then(|v| v.as_object()) {
            for (name, value) in quotas {
                if let Some(obj) = value.as_object() {
                    let used = obj.get("used").and_then(|v| v.as_f64()).unwrap_or(0.0);
                    let limit = obj.get("limit").and_then(|v| v.as_f64()).unwrap_or(0.0);
                    if limit > 0.0 {
                        let pct = usage_percent_from_used_limit(used, limit);
                        limits.push(UsageLimit {
                            name: format!("{} (remote)", humanize_key(name)),
                            usage_percent: pct,
                            resets_at: reset_date.clone(),
                        });
                        extra_info.push((
                            humanize_key(name),
                            format!("{} / {} used", used as u64, limit as u64),
                        ));
                    }
                }
            }
        }

        if let Some(ref rd) = reset_date {
            let relative = crate::usage::format_reset_time(rd);
            extra_info.push(("Resets in".to_string(), relative));
        }
    }

    // Local usage tracking
    let usage = crate::copilot_usage::get_usage();

    extra_info.push((
        "Today".to_string(),
        format!(
            "{} premium + {} agent = {} total ({} in + {} out)",
            usage.today.premium_requests,
            usage
                .today
                .requests
                .saturating_sub(usage.today.premium_requests),
            usage.today.requests,
            format_token_count(usage.today.input_tokens),
            format_token_count(usage.today.output_tokens),
        ),
    ));
    extra_info.push((
        "This month".to_string(),
        format!(
            "{} premium + {} agent = {} total ({} in + {} out)",
            usage.month.premium_requests,
            usage
                .month
                .requests
                .saturating_sub(usage.month.premium_requests),
            usage.month.requests,
            format_token_count(usage.month.input_tokens),
            format_token_count(usage.month.output_tokens),
        ),
    ));
    extra_info.push((
        "All time".to_string(),
        format!(
            "{} premium + {} agent = {} total ({} in + {} out)",
            usage.all_time.premium_requests,
            usage
                .all_time
                .requests
                .saturating_sub(usage.all_time.premium_requests),
            usage.all_time.requests,
            format_token_count(usage.all_time.input_tokens),
            format_token_count(usage.all_time.output_tokens),
        ),
    ));

    Some(ProviderUsage {
        provider_name: "GitHub Copilot".to_string(),
        limits,
        extra_info,
        hard_limit_reached: false,
        openai_credits: None,
        openai_reset_credits: None,
        anthropic_limit_reset: None,
        error: None,
        oauth_source_key: None,
        last_used_unix_secs: None,
    })
}

/// Jcode subscription: monthly inference spending and included daily feature allowances, plus an upgrade hint
/// when an allowance is running low, so users see the limit before a feature
/// stops working rather than after.
pub(super) async fn fetch_jcode_usage_report() -> Option<ProviderUsage> {
    match crate::subscription_api::fetch_subscription_me().await {
        Ok(me) => Some(jcode_usage_report(&me)),
        Err(error) => Some(ProviderUsage {
            provider_name: crate::subscription_catalog::JCODE_PROVIDER_DISPLAY_NAME.to_string(),
            error: Some(format!("{error:#}")),
            ..Default::default()
        }),
    }
}

/// Share of a daily allowance at which Jcode starts suggesting an upgrade.
pub(crate) const JCODE_UPGRADE_HINT_PERCENT: f32 = 80.0;

pub(crate) fn jcode_usage_report(me: &crate::subscription_api::SubscriptionMe) -> ProviderUsage {
    let mut limits = Vec::new();
    let mut extra_info = vec![(
        "Plan".to_string(),
        crate::subscription_catalog::JcodeTier::parse(&me.tier)
            .map(|tier| tier.display_name().to_string())
            .unwrap_or_else(|| me.tier.clone()),
    )];
    let mut hard_limit_reached = false;
    let usage = &me.usage;
    if usage.budget_usd.is_finite() && usage.budget_usd > 0.0 {
        limits.push(UsageLimit {
            name: "Inference spending limit (monthly)".to_string(),
            usage_percent: usage_percent_from_used_limit(usage.used_usd, usage.budget_usd),
            resets_at: usage.resets_at.clone(),
        });
        if usage.used_usd.is_finite() {
            let used = usage.used_usd.max(0.0);
            hard_limit_reached = used >= usage.budget_usd;
            extra_info.push((
                "Inference spending limit remaining".to_string(),
                format!("${:.2}", (usage.budget_usd - used).max(0.0)),
            ));
            extra_info.push((
                "Inference spending".to_string(),
                format!("${:.2} / ${:.2}", used, usage.budget_usd),
            ));
        }
    }
    if let Some(jev) = &me.jev_usage {
        let mut worst = 0.0f32;
        for (label, feature) in [
            ("Memory recall (daily)", &jev.memory),
            ("Browser automation (daily)", &jev.browser),
        ] {
            if feature.limit == 0 {
                continue;
            }
            let percent = usage_percent_from_used_limit(feature.used as f64, feature.limit as f64);
            worst = worst.max(percent);
            hard_limit_reached |= feature.used >= feature.limit;
            limits.push(UsageLimit {
                name: label.to_string(),
                usage_percent: percent,
                resets_at: jev.resets_at.clone(),
            });
        }
        let upgrade_link = jev.upgrade_url.as_deref().filter(|url| {
            url.starts_with("https://jcode.sh/") || url.starts_with("https://www.jcode.sh/")
        });
        if worst >= JCODE_UPGRADE_HINT_PERCENT
            && let (Some(tier), Some(url)) = (jev.upgrade_tier.as_deref(), upgrade_link)
        {
            let name = crate::subscription_catalog::JcodeTier::parse(tier)
                .map(|tier| tier.display_name().to_string())
                .unwrap_or_else(|| tier.to_string());
            extra_info.push((
                "Upgrade".to_string(),
                format!("{name} raises daily limits: {url}"),
            ));
        }
    }
    ProviderUsage {
        provider_name: crate::subscription_catalog::JCODE_PROVIDER_DISPLAY_NAME.to_string(),
        limits,
        extra_info,
        hard_limit_reached,
        ..Default::default()
    }
}

// Purpose: Collect OpenRouter usage, Gemini key status and Cursor plan or key details.
// Invariants: Keep native Cursor and API-key paths distinct and avoid inferring Gemini spend from validity.
// Outbound module/file tree:
// crates/jcode-base/src/usage/compatible_reports.rs
// ├── crates/jcode-base/src/auth/account_store/display.rs
// ├── crates/jcode-base/src/auth/cursor.rs
// ├── crates/jcode-base/src/auth/gemini.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/usage/model.rs
// ├── crates/jcode-base/src/usage/provider_fetch.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-core/src/lib_http_client.rs
// ├── crates/jcode-usage-types/src/lib.rs
// ├── external: Cursor API [runtime]
// ├── external: Gemini API [runtime]
// ├── external: OpenRouter API [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/usage/compatible_reports.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-base/src/usage/provider_quota_tests.rs
// └── crates/jcode-base/src/usage/tasks.rs
use super::*;

pub(super) async fn fetch_openrouter_usage_report() -> Option<ProviderUsage> {
    let api_key = openrouter_api_key()?;

    let client = crate::provider::shared_http_client();

    let (key_resp, credits_resp) = tokio::join!(
        client
            .get("https://openrouter.ai/api/v1/key")
            .header("Authorization", format!("Bearer {}", api_key))
            .send(),
        client
            .get("https://openrouter.ai/api/v1/credits")
            .header("Authorization", format!("Bearer {}", api_key))
            .send()
    );

    let mut limits = Vec::new();
    let mut extra_info = Vec::new();

    if let Ok(resp) = credits_resp
        && resp.status().is_success()
        && let Ok(json) = resp.json::<serde_json::Value>().await
        && let Some(data) = json.get("data")
    {
        let total_credits = data
            .get("total_credits")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0);
        let total_usage = data
            .get("total_usage")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0);
        let balance = total_credits - total_usage;

        if total_credits > 0.0 {
            let usage_pct = usage_percent_from_used_limit(total_usage, total_credits);
            limits.push(UsageLimit {
                name: "Credits".to_string(),
                usage_percent: usage_pct,
                resets_at: None,
            });
        }

        extra_info.push((
            "Balance".to_string(),
            format!("${:.2} / ${:.2}", balance, total_credits),
        ));
    }

    if let Ok(resp) = key_resp
        && resp.status().is_success()
        && let Ok(json) = resp.json::<serde_json::Value>().await
        && let Some(data) = json.get("data")
    {
        let usage_daily = data
            .get("usage_daily")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0);
        let usage_weekly = data
            .get("usage_weekly")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0);
        let usage_monthly = data
            .get("usage_monthly")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0);

        extra_info.push(("Today".to_string(), format!("${:.2}", usage_daily)));
        extra_info.push(("This week".to_string(), format!("${:.2}", usage_weekly)));
        extra_info.push(("This month".to_string(), format!("${:.2}", usage_monthly)));

        if let Some(limit) = data.get("limit").and_then(|v| v.as_f64()) {
            let remaining = data
                .get("limit_remaining")
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0);
            let pct = usage_percent_from_remaining_limit(remaining, limit);
            limits.push(UsageLimit {
                name: "Key limit".to_string(),
                usage_percent: pct,
                resets_at: None,
            });
            extra_info.push((
                "Key limit".to_string(),
                format!("${:.2} / ${:.2}", remaining, limit),
            ));
        }
    }

    if limits.is_empty() && extra_info.is_empty() {
        return None;
    }

    Some(ProviderUsage {
        provider_name: "OpenRouter".to_string(),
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

pub(super) fn openrouter_api_key() -> Option<String> {
    if let Ok(key) = jcode_env::var("OPENROUTER_API_KEY") {
        return (!key.is_empty()).then_some(key);
    }
    let Ok(dir) = crate::storage::app_config_dir() else {
        return None;
    };
    let config_path = dir.join("openrouter.env");
    crate::storage::harden_secret_file_permissions(&config_path);
    let Ok(content) = std::fs::read_to_string(config_path) else {
        return None;
    };
    content
        .lines()
        .find_map(|line| line.strip_prefix("OPENROUTER_API_KEY="))
        .map(|k| k.trim().to_string())
        .filter(|k| !k.is_empty())
}

/// Gemini API key validity report. Google does not expose per-key spend or
/// quota through a public API, so this is a free `models.list` probe plus the
/// local activity ledger.
pub(super) async fn fetch_gemini_usage_report() -> Option<ProviderUsage> {
    let api_key = auth::gemini::api_key()?;

    let client = crate::provider::shared_http_client();
    let response = client
        .get("https://generativelanguage.googleapis.com/v1beta/models?pageSize=1")
        .header("x-goog-api-key", api_key)
        .timeout(std::time::Duration::from_secs(10))
        .send()
        .await;

    let status = match response {
        Ok(response) => {
            let status = response.status();
            if status.is_success() {
                "valid".to_string()
            } else if status.as_u16() == 400 || status.as_u16() == 401 || status.as_u16() == 403 {
                format!("invalid or unauthorized ({})", status.as_u16())
            } else if status.as_u16() == 429 {
                "rate limited (429)".to_string()
            } else {
                format!("check failed ({})", status.as_u16())
            }
        }
        Err(e) => format!("check failed ({})", e),
    };

    Some(ProviderUsage {
        provider_name: "Google Gemini (API key)".to_string(),
        limits: Vec::new(),
        extra_info: vec![("Key status".to_string(), status)],
        hard_limit_reached: false,
        openai_credits: None,
        openai_reset_credits: None,
        anthropic_limit_reset: None,
        error: None,
        oauth_source_key: None,
        last_used_unix_secs: None,
    })
}

/// Cursor monthly plan usage from the dashboard endpoint. Works with any
/// direct credential (auth.json token, vscdb token, or an exchanged API
/// key). When the usage call fails, falls back to the `/v0/me` probe so the
/// key status / plan tier is still surfaced.
pub(super) async fn fetch_cursor_usage_report() -> Option<ProviderUsage> {
    if !auth::cursor::has_cursor_native_auth() {
        return None;
    }

    let client = crate::provider::shared_http_client();
    let tokens = match auth::cursor::resolve_direct_tokens(&client).await {
        Ok(tokens) => tokens,
        // A valid API key whose exchange is temporarily down should still
        // surface key status instead of only a credentials error.
        Err(_) => return Some(cursor_key_status_report().await),
    };

    let response = client
        .post("https://api2.cursor.sh/aiserver.v1.DashboardService/GetCurrentPeriodUsage")
        .header("Authorization", format!("Bearer {}", tokens.access_token))
        .header("Content-Type", "application/json")
        .header("Accept", "application/json")
        .timeout(std::time::Duration::from_secs(10))
        .body("{}")
        .send()
        .await;

    match response {
        Ok(response) if response.status().is_success() => {
            let json: serde_json::Value = response.json().await.unwrap_or(serde_json::Value::Null);
            let report = cursor_plan_usage_report(&json);
            // A 200 with neither usage fields nor membership info carries
            // nothing usable; fall back to the key-status probe. Membership
            // without usage still shows the plan label.
            let has_membership =
                json.get("membershipType").is_some() || json.get("spendLimitUsage").is_some();
            if report.limits.is_empty() && !has_membership {
                return Some(cursor_key_status_report().await);
            }
            Some(report)
        }
        _ => Some(cursor_key_status_report().await),
    }
}

pub(super) fn cursor_plan_usage_report(json: &serde_json::Value) -> ProviderUsage {
    let plan = json
        .get("planUsage")
        .cloned()
        .unwrap_or(serde_json::Value::Null);

    let membership = json
        .get("spendLimitUsage")
        .filter(|usage| usage.get("limitType").and_then(|v| v.as_str()) == Some("team"))
        .map(|_| "Team")
        .or_else(|| json.get("membershipType").and_then(|v| v.as_str()))
        .unwrap_or("Pro");
    let mut chars = membership.chars();
    let membership_title: String = match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => "Pro".to_string(),
    };

    let resets_at = json
        .get("billingCycleEnd")
        .and_then(reset_timestamp_from_json_value);

    let mut limits = Vec::new();
    for (name, key) in [
        ("Included", "totalPercentUsed"),
        ("Auto", "autoPercentUsed"),
        ("API", "apiPercentUsed"),
    ] {
        let Some(percent) = plan.get(key).and_then(|v| v.as_f64()) else {
            continue;
        };
        limits.push(UsageLimit {
            name: name.to_string(),
            usage_percent: percent.clamp(0.0, 100.0) as f32,
            resets_at: resets_at.clone(),
        });
    }

    ProviderUsage {
        provider_name: format!("Cursor {}", membership_title),
        limits,
        extra_info: Vec::new(),
        hard_limit_reached: false,
        openai_credits: None,
        openai_reset_credits: None,
        anthropic_limit_reset: None,
        error: None,
        oauth_source_key: None,
        last_used_unix_secs: None,
    }
}

/// Fallback key-status probe. The `/v0/me` error body still tells us the key
/// is live and which plan tier it is on when the usage endpoint is out of
/// reach.
async fn cursor_key_status_report() -> ProviderUsage {
    let api_key = match auth::cursor::load_api_key() {
        Ok(api_key) => api_key,
        Err(e) => {
            return ProviderUsage {
                provider_name: "Cursor".to_string(),
                error: Some(format!("Cursor usage unavailable: {}", e)),
                ..Default::default()
            };
        }
    };

    let client = crate::provider::shared_http_client();
    let response = client
        .get("https://api.cursor.com/v0/me")
        .basic_auth(&api_key, Option::<&str>::None)
        .header("Accept", "application/json")
        .timeout(std::time::Duration::from_secs(10))
        .send()
        .await;

    let mut extra_info = Vec::new();
    match response {
        Ok(response) => {
            let status = response.status();
            let body: serde_json::Value = response.json().await.unwrap_or(serde_json::Value::Null);
            if status.is_success() {
                extra_info.push(("Key status".to_string(), "valid".to_string()));
                if let Some(email) = body.get("email").and_then(|v| v.as_str()) {
                    extra_info.push(("Account".to_string(), mask_email(email)));
                }
            } else if let Some(error) = body.get("error").and_then(|v| v.as_str()) {
                if error.contains("free users") {
                    // Key is live; the admin API is just gated to paid plans.
                    extra_info.push(("Key status".to_string(), "valid".to_string()));
                    extra_info.push(("Plan".to_string(), "free".to_string()));
                    extra_info.push((
                        "Usage API".to_string(),
                        "requires Cursor Pro (admin API)".to_string(),
                    ));
                } else {
                    extra_info.push((
                        "Key status".to_string(),
                        format!("{} ({})", error, status.as_u16()),
                    ));
                }
            } else {
                extra_info.push((
                    "Key status".to_string(),
                    format!("check failed ({})", status.as_u16()),
                ));
            }
        }
        Err(e) => {
            extra_info.push(("Key status".to_string(), format!("check failed ({})", e)));
        }
    }

    ProviderUsage {
        provider_name: "Cursor".to_string(),
        limits: Vec::new(),
        extra_info,
        hard_limit_reached: false,
        openai_credits: None,
        openai_reset_credits: None,
        anthropic_limit_reset: None,
        error: None,
        oauth_source_key: None,
        last_used_unix_secs: None,
    }
}

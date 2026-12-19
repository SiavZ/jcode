// Purpose: Read DeepSeek and Moonshot balances and parse Kimi and Z.ai quota windows.
// Invariants: Use the matching regional endpoint and preserve explicit window values.
// Outbound module/file tree:
// crates/jcode-base/src/usage/key_quotas.rs
// ├── crates/jcode-base/src/usage/model.rs
// ├── crates/jcode-base/src/usage/provider_fetch.rs
// ├── crates/jcode-provider-core/src/lib_http_client.rs
// ├── crates/jcode-usage-types/src/lib.rs
// ├── external: DeepSeek and Moonshot APIs [runtime]
// ├── external: Kimi and Z.ai APIs [runtime]
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: url [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/usage/key_quotas.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-base/src/usage/api_keys.rs
// └── crates/jcode-base/src/usage/provider_quota_tests.rs
use super::*;

pub(super) const HTTP_TIMEOUT: Duration = Duration::from_secs(10);

/// DeepSeek exposes a real balance endpoint for plain API keys.
pub(super) async fn fetch_deepseek_balance(api_key: &str) -> Result<Vec<(String, String)>> {
    let client = crate::provider::shared_http_client();
    let response = client
        .get("https://api.deepseek.com/user/balance")
        .header("Authorization", format!("Bearer {}", api_key))
        .header("Accept", "application/json")
        .timeout(HTTP_TIMEOUT)
        .send()
        .await
        .context("balance request failed")?;
    if !response.status().is_success() {
        anyhow::bail!("HTTP {}", response.status());
    }
    let json: serde_json::Value = response.json().await.context("invalid balance response")?;

    let mut lines = Vec::new();
    if let Some(available) = json.get("is_available").and_then(|v| v.as_bool()) {
        lines.push((
            "Key status".to_string(),
            if available {
                "valid (balance available)".to_string()
            } else {
                "balance exhausted".to_string()
            },
        ));
    }
    if let Some(infos) = json.get("balance_infos").and_then(|v| v.as_array()) {
        for info in infos {
            let currency = info.get("currency").and_then(|v| v.as_str()).unwrap_or("?");
            let total = info
                .get("total_balance")
                .and_then(|v| v.as_str())
                .unwrap_or("?");
            let mut detail = format!("{} {}", total, currency);
            let topped_up = info.get("topped_up_balance").and_then(|v| v.as_str());
            let granted = info.get("granted_balance").and_then(|v| v.as_str());
            if let (Some(topped_up), Some(granted)) = (topped_up, granted) {
                detail.push_str(&format!(" ({} paid + {} granted)", topped_up, granted));
            }
            lines.push(("Balance".to_string(), detail));
        }
    }
    if lines.is_empty() {
        anyhow::bail!("no balance info in response");
    }
    Ok(lines)
}

/// Moonshot exposes `GET /v1/users/me/balance` for plain API keys.
pub(super) async fn fetch_moonshot_balance(
    api_key: &str,
    api_base: &str,
) -> Result<Vec<(String, String)>> {
    let base = api_base.trim_end_matches('/');
    let currency = if base.contains("moonshot.cn") {
        "CNY"
    } else {
        "USD"
    };
    let client = crate::provider::shared_http_client();
    let response = client
        .get(format!("{}/users/me/balance", base))
        .header("Authorization", format!("Bearer {}", api_key))
        .header("Accept", "application/json")
        .timeout(HTTP_TIMEOUT)
        .send()
        .await
        .context("balance request failed")?;
    if !response.status().is_success() {
        anyhow::bail!("HTTP {}", response.status());
    }
    let json: serde_json::Value = response.json().await.context("invalid balance response")?;
    let data = json
        .get("data")
        .ok_or_else(|| anyhow::anyhow!("no balance data in response"))?;

    let mut lines = Vec::new();
    if let Some(available) = data.get("available_balance").and_then(|v| v.as_f64()) {
        lines.push((
            "Balance".to_string(),
            format!("{:.2} {} available", available, currency),
        ));
        lines.push((
            "Key status".to_string(),
            if available > 0.0 {
                "valid (balance available)".to_string()
            } else {
                "balance exhausted".to_string()
            },
        ));
    }
    if let (Some(cash), Some(voucher)) = (
        data.get("cash_balance").and_then(|v| v.as_f64()),
        data.get("voucher_balance").and_then(|v| v.as_f64()),
    ) {
        lines.push((
            "Balance breakdown".to_string(),
            format!("{:.2} cash + {:.2} voucher {}", cash, voucher, currency),
        ));
    }
    if lines.is_empty() {
        anyhow::bail!("no balance fields in response");
    }
    Ok(lines)
}

/// Kimi Code exposes per-window quota through the coding usage endpoint.
pub(super) async fn fetch_kimi_usage_limits(api_key: &str) -> Result<Vec<UsageLimit>> {
    let client = crate::provider::shared_http_client();
    let response = client
        .get("https://api.kimi.com/coding/v1/usages")
        .header("Authorization", format!("Bearer {}", api_key))
        .header("Accept", "application/json")
        .timeout(HTTP_TIMEOUT)
        .send()
        .await
        .context("usage request failed")?;
    if !response.status().is_success() {
        anyhow::bail!("HTTP {}", response.status());
    }
    let json: serde_json::Value = response.json().await.context("invalid usage response")?;
    Ok(parse_kimi_usage_limits(&json))
}

/// Pure parse of the Kimi usage payload: a `usage` summary plus `limits[]`
/// (each with a `window` descriptor) or a legacy `usages` map (`limit_5h` /
/// `limit_7d` / `limit_30d`). Every documented shape is accepted because the
/// backend has shipped all of them at different times. Explicit windows win
/// over the summary when both describe the same bucket.
pub(super) fn parse_kimi_usage_limits(json: &serde_json::Value) -> Vec<UsageLimit> {
    let mut limits: Vec<UsageLimit> = Vec::new();

    if let Some(raw_limits) = json.get("limits").and_then(|v| v.as_array()) {
        for raw in raw_limits {
            let window = raw
                .get("window")
                .cloned()
                .unwrap_or(serde_json::Value::Null);
            let duration = window.get("duration").and_then(|v| v.as_f64());
            let unit = window
                .get("timeUnit")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_ascii_uppercase();
            let minutes = duration.map(|d| {
                if unit.contains("HOUR") {
                    d * 60.0
                } else if unit.contains("DAY") {
                    d * 1440.0
                } else {
                    d
                }
            });
            let fallback = format!("Limit {}", limits.len() + 1);
            let label = kimi_window_label(minutes, &fallback);
            let detail = raw.get("detail").unwrap_or(raw);
            if let Some(limit) = kimi_parse_row(detail, &label) {
                limits.push(limit);
            }
        }
    }

    if let Some(usages) = json.get("usages").and_then(|v| v.as_object()) {
        for (key, raw) in usages {
            let minutes = match key.as_str() {
                "limit_5h" => Some(300.0),
                "limit_7d" => Some(10080.0),
                "limit_30d" => Some(43200.0),
                _ => None,
            };
            let label = kimi_window_label(minutes, key);
            let usage_percent = raw
                .get("used_ratio")
                .and_then(|v| v.as_f64())
                .map(|ratio| (ratio * 100.0).clamp(0.0, 100.0) as f32);
            let resets_at = ["reset_time", "resetTime"]
                .iter()
                .find_map(|k| raw.get(k).and_then(reset_timestamp_from_json_value));
            if let Some(usage_percent) = usage_percent {
                limits.push(UsageLimit {
                    name: label,
                    usage_percent,
                    resets_at,
                });
            }
        }
    }

    // The summary row only fills in Weekly when no explicit window reported
    // it; dedup below keeps the first occurrence, so this must come last.
    if let Some(usage) = json.get("usage")
        && let Some(limit) = kimi_parse_row(usage, "Weekly")
    {
        limits.push(limit);
    }

    let mut seen = std::collections::HashSet::new();
    limits.retain(|limit| seen.insert(limit.name.clone()));

    let rank = |name: &str| match name {
        "5-hour" => 0,
        "Weekly" => 1,
        "Monthly" => 2,
        _ => 3,
    };
    limits.sort_by_key(|limit| rank(&limit.name));
    limits
}

fn kimi_parse_row(raw: &serde_json::Value, label: &str) -> Option<UsageLimit> {
    let limit = raw.get("limit").and_then(|v| v.as_f64());
    let used = raw.get("used").and_then(|v| v.as_f64()).or_else(|| {
        match (limit, raw.get("remaining").and_then(|v| v.as_f64())) {
            (Some(limit), Some(remaining)) => Some((limit - remaining).max(0.0)),
            _ => None,
        }
    });
    if used.is_none() && limit.is_none() {
        return None;
    }
    let usage_percent = raw
        .get("percentage")
        .and_then(|v| v.as_f64())
        .map(|pct| pct.clamp(0.0, 100.0) as f32)
        .or_else(|| match (used, limit) {
            (Some(used), Some(limit)) => Some(usage_percent_from_used_limit(used, limit)),
            _ => None,
        })?;
    let resets_at = ["resetTime", "resetAt", "reset_time"]
        .iter()
        .find_map(|key| raw.get(key).and_then(reset_timestamp_from_json_value));
    Some(UsageLimit {
        name: label.to_string(),
        usage_percent,
        resets_at,
    })
}

fn kimi_window_label(minutes: Option<f64>, fallback: &str) -> String {
    match minutes {
        Some(300.0) => "5-hour".to_string(),
        Some(10080.0) => "Weekly".to_string(),
        Some(m) if (43200.0..=44640.0).contains(&m) => "Monthly".to_string(),
        Some(m) if m > 0.0 && m % 1440.0 == 0.0 => format!("{}d limit", kimi_fmt_num(m / 1440.0)),
        Some(m) if m > 0.0 && m % 60.0 == 0.0 => format!("{}h limit", kimi_fmt_num(m / 60.0)),
        _ => fallback.to_string(),
    }
}

fn kimi_fmt_num(value: f64) -> String {
    if value.fract() == 0.0 {
        format!("{}", value as i64)
    } else {
        format!("{}", value)
    }
}

/// Quota endpoint for the region the Z.ai profile talks to. Keys are
/// region-specific: international (`api.z.ai`) keys are rejected by the
/// mainland Zhipu host (`open.bigmodel.cn`) and vice versa, so follow the
/// profile's API base. Unknown hosts (custom proxies) default to `api.z.ai`.
pub(super) fn zai_quota_url(api_base: &str) -> String {
    let host = match url::Url::parse(api_base) {
        Ok(url) => url.host_str().map(str::to_ascii_lowercase),
        Err(_) => None,
    };
    let origin = match host.as_deref() {
        Some(host) if host == "bigmodel.cn" || host.ends_with(".bigmodel.cn") => {
            "https://open.bigmodel.cn"
        }
        _ => "https://api.z.ai",
    };
    format!("{}/api/monitor/usage/quota/limit", origin)
}

/// Z.ai GLM Coding Plan exposes plan quota windows (5-hour, weekly, and MCP
/// monthly) through the monitor quota endpoint. Pay-as-you-go keys are
/// rejected, which the caller uses as the fallback signal.
pub(super) async fn fetch_zai_coding_plan_limits(
    api_base: &str,
    api_key: &str,
) -> Result<Vec<UsageLimit>> {
    let client = crate::provider::shared_http_client();
    let response = client
        .get(zai_quota_url(api_base))
        .header("Authorization", format!("Bearer {}", api_key))
        .header("Accept", "application/json")
        .timeout(HTTP_TIMEOUT)
        .send()
        .await
        .context("usage request failed")?;
    if !response.status().is_success() {
        anyhow::bail!("HTTP {}", response.status());
    }
    let json: serde_json::Value = response.json().await.context("invalid usage response")?;
    Ok(parse_zai_coding_plan_limits(&json))
}

/// Pure parse of the Coding Plan quota payload: `limits[]` rows are either
/// `TOKENS_LIMIT` windows (`unit` 6 is the weekly bucket, anything else the
/// 5-hour bucket) or a `TIME_LIMIT` row for MCP monthly usage.
pub(super) fn parse_zai_coding_plan_limits(json: &serde_json::Value) -> Vec<UsageLimit> {
    let root = json.get("data").filter(|v| v.is_object()).unwrap_or(json);
    let Some(raw_limits) = root.get("limits").and_then(|v| v.as_array()) else {
        return Vec::new();
    };

    let mut limits = Vec::new();
    for raw in raw_limits {
        let resets_at = ["nextResetTime", "resetAt", "reset_time"]
            .iter()
            .find_map(|key| raw.get(key).and_then(reset_timestamp_from_json_value));
        let percent = raw
            .get("percentage")
            .and_then(|v| v.as_f64())
            .map(|pct| pct.clamp(0.0, 100.0) as f32);
        let (name, usage_percent) = match raw.get("type").and_then(|v| v.as_str()) {
            Some("TOKENS_LIMIT") => {
                let unit = raw.get("unit").and_then(|v| v.as_f64());
                let name = if unit == Some(6.0) {
                    "Weekly"
                } else {
                    "5-hour"
                };
                let Some(usage_percent) = percent else {
                    continue;
                };
                (name, usage_percent)
            }
            Some("TIME_LIMIT") => {
                let usage_percent = percent.or_else(|| {
                    match (
                        raw.get("currentValue").and_then(|v| v.as_f64()),
                        raw.get("usage").and_then(|v| v.as_f64()),
                    ) {
                        (Some(current), Some(limit)) if limit > 0.0 => {
                            Some(((current / limit) * 100.0).clamp(0.0, 100.0) as f32)
                        }
                        _ => None,
                    }
                });
                let Some(usage_percent) = usage_percent else {
                    continue;
                };
                ("MCP monthly", usage_percent)
            }
            _ => continue,
        };
        limits.push(UsageLimit {
            name: name.to_string(),
            usage_percent,
            resets_at,
        });
    }

    let rank = |name: &str| match name {
        "5-hour" => 0,
        "Weekly" => 1,
        _ => 2,
    };
    limits.sort_by_key(|limit| rank(&limit.name));
    limits
}

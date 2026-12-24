// Purpose: Turn WHAM rate limit objects into labeled usage windows.
// Invariants: The label comes from the reported duration and falls back to the name given by the caller.
// Outbound module/file tree:
// crates/jcode-base/src/usage/openai_helpers/wham_windows.rs
// ├── crates/jcode-base/src/usage/openai_helpers.rs
// ├── crates/jcode-usage-types/src/lib.rs
// ├── external: chrono [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/usage/openai_helpers/wham_windows.rs
// └── crates/jcode-base/src/usage/openai_helpers.rs
use super::{UsageLimit, clamp_percent, parse_f32_value};

fn parse_window_seconds(obj: &serde_json::Map<String, serde_json::Value>) -> Option<u64> {
    ["limit_window_seconds", "window_seconds"]
        .iter()
        .find_map(|key| obj.get(*key).and_then(|value| value.as_u64()))
}

fn window_duration_label(seconds: u64) -> String {
    const HOUR: u64 = 60 * 60;
    const DAY: u64 = 24 * HOUR;

    // OpenAI's monthly agentic pool is reported as a calendar-like duration
    // (currently 2,628,000 seconds), rather than an exact multiple of days.
    if (28 * DAY..=32 * DAY).contains(&seconds) {
        return "Monthly window".to_string();
    }
    if seconds >= DAY && seconds.is_multiple_of(DAY) {
        let days = seconds / DAY;
        return format!("{days}-day window");
    }
    if seconds >= HOUR && seconds.is_multiple_of(HOUR) {
        let hours = seconds / HOUR;
        return format!("{hours}-hour window");
    }

    format!("{}-second window", seconds)
}

fn parse_wham_window(window: &serde_json::Value, fallback_name: &str) -> Option<UsageLimit> {
    let obj = window.as_object()?;
    let used_percent = obj
        .get("used_percent")
        .and_then(parse_f32_value)
        .map(clamp_percent)?;
    let resets_at = obj.get("reset_at").and_then(parse_f32_value).map(|ts| {
        chrono::DateTime::from_timestamp(ts as i64, 0)
            .map(|dt| dt.to_rfc3339())
            .unwrap_or_else(|| format!("{}", ts as i64))
    });
    Some(UsageLimit {
        name: parse_window_seconds(obj)
            .map(window_duration_label)
            .unwrap_or_else(|| fallback_name.to_string()),
        usage_percent: used_percent,
        resets_at,
    })
}

pub(super) fn parse_wham_rate_limit(
    rl: &serde_json::Value,
    primary_name: &str,
    secondary_name: &str,
) -> Vec<UsageLimit> {
    let mut out = Vec::new();
    if let Some(pw) = rl.get("primary_window")
        && let Some(limit) = parse_wham_window(pw, primary_name)
    {
        out.push(limit);
    }
    if let Some(sw) = rl.get("secondary_window")
        && !sw.is_null()
        && let Some(limit) = parse_wham_window(sw, secondary_name)
    {
        out.push(limit);
    }
    out
}

pub(super) fn qualify_additional_limit(limit_name: &str, mut limit: UsageLimit) -> UsageLimit {
    let duration = limit.name.strip_suffix(" window").unwrap_or(&limit.name);
    let duration = match duration {
        "5-hour" => "5h",
        "7-day" => "7d",
        other => other,
    };
    limit.name = format!("{limit_name} ({duration})");
    limit
}

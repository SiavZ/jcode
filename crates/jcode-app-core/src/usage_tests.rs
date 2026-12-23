// Purpose: Check usage defaults, reset boundaries and compact formatting.
// Invariants: Cover synchronous access outside a runtime and reset windows on both sides of expiry.
// Outbound module/file tree:
// crates/jcode-app-core/src/usage_tests.rs
// ├── crates/jcode-app-core/src/usage_tests/provider_reports.rs
// ├── crates/jcode-base/src/usage.rs
// ├── external: chrono [test]
// └── external: std [test]
use super::*;

#[test]
fn test_usage_data_default() {
    let data = UsageData::default();
    assert!(data.is_stale());
    assert_eq!(data.five_hour_percent(), "0%");
    assert_eq!(data.seven_day_percent(), "0%");
}

#[test]
fn test_usage_percent_format() {
    let data = UsageData {
        five_hour: 0.42,
        seven_day: 0.156,
        ..Default::default()
    };
    assert_eq!(data.five_hour_percent(), "42%");
    assert_eq!(data.seven_day_percent(), "16%");
}

#[test]
fn test_humanize_key() {
    assert_eq!(humanize_key("five_hour"), "Five Hour");
    assert_eq!(humanize_key("seven_day_opus"), "Seven Day Opus");
    assert_eq!(humanize_key("plan"), "Plan");
}

#[test]
fn test_get_sync_without_runtime_does_not_panic() {
    let result = std::panic::catch_unwind(get_sync);
    assert!(
        result.is_ok(),
        "get_sync should not require a Tokio runtime"
    );
}

#[test]
fn test_get_openai_usage_sync_without_runtime_does_not_panic() {
    let result = std::panic::catch_unwind(get_openai_usage_sync);
    assert!(
        result.is_ok(),
        "get_openai_usage_sync should not require a Tokio runtime"
    );
}

#[test]
fn test_usage_data_becomes_stale_when_reset_time_has_passed() {
    let data = UsageData {
        five_hour: 0.42,
        five_hour_resets_at: Some("2020-01-01T00:00:00Z".to_string()),
        fetched_at: Some(Instant::now()),
        ..Default::default()
    };

    assert!(
        data.is_stale(),
        "usage data should refresh once a reset window has passed"
    );
}

#[test]
fn test_openai_usage_data_becomes_stale_when_reset_time_has_passed() {
    let data = OpenAIUsageData {
        five_hour: Some(OpenAIUsageWindow {
            name: "5-hour".to_string(),
            usage_ratio: 0.42,
            resets_at: Some("2020-01-01T00:00:00Z".to_string()),
        }),
        fetched_at: Some(Instant::now()),
        ..Default::default()
    };

    assert!(
        data.is_stale(),
        "OpenAI usage data should refresh once a reset window has passed"
    );
}

#[test]
fn test_usage_data_display_snapshot_clears_passed_reset_window() {
    let data = UsageData {
        five_hour: 0.73,
        five_hour_resets_at: Some("2020-01-01T00:00:00Z".to_string()),
        seven_day: 0.41,
        seven_day_resets_at: Some("3020-01-01T00:00:00Z".to_string()),
        fetched_at: Some(Instant::now()),
        ..Default::default()
    };

    let snapshot = data.display_snapshot();
    assert_eq!(snapshot.five_hour, 0.0);
    assert!(snapshot.five_hour_resets_at.is_none());
    assert_eq!(snapshot.seven_day, 0.41);
    assert_eq!(
        snapshot.seven_day_resets_at.as_deref(),
        Some("3020-01-01T00:00:00Z")
    );
}

#[test]
fn test_openai_usage_data_display_snapshot_clears_passed_reset_window() {
    let data = OpenAIUsageData {
        five_hour: Some(OpenAIUsageWindow {
            name: "5-hour".to_string(),
            usage_ratio: 0.88,
            resets_at: Some("2020-01-01T00:00:00Z".to_string()),
        }),
        seven_day: Some(OpenAIUsageWindow {
            name: "7-day".to_string(),
            usage_ratio: 0.31,
            resets_at: Some("3020-01-01T00:00:00Z".to_string()),
        }),
        hard_limit_reached: true,
        fetched_at: Some(Instant::now()),
        ..Default::default()
    };

    let snapshot = data.display_snapshot();
    assert_eq!(
        snapshot.five_hour.as_ref().map(|w| w.usage_ratio),
        Some(0.0)
    );
    assert_eq!(
        snapshot
            .five_hour
            .as_ref()
            .and_then(|w| w.resets_at.as_deref()),
        None
    );
    assert_eq!(
        snapshot.seven_day.as_ref().map(|w| w.usage_ratio),
        Some(0.31)
    );
    assert!(!snapshot.hard_limit_reached);
}

#[test]
fn test_provider_usage_cache_is_not_fresh_after_reset_boundary() {
    let report = ProviderUsage {
        provider_name: "OpenAI".to_string(),
        limits: vec![UsageLimit {
            name: "5-hour window".to_string(),
            usage_percent: 100.0,
            resets_at: Some("2020-01-01T00:00:00Z".to_string()),
        }],
        ..Default::default()
    };

    assert!(!provider_usage_cache_is_fresh(
        Instant::now(),
        Instant::now(),
        &report,
    ));
}

#[test]
fn test_mask_email_censors_local_part() {
    assert_eq!(mask_email("jeremyh1@uw.edu"), "j***1@uw.edu");
    assert_eq!(mask_email("ab@example.com"), "a*@example.com");
}

#[test]
fn test_format_usage_bar() {
    let bar = format_usage_bar(50.0, 10);
    assert!(bar.contains("█████░░░░░"));
    assert!(bar.contains("50%"));

    let bar = format_usage_bar(0.0, 10);
    assert!(bar.contains("░░░░░░░░░░"));
    assert!(bar.contains("0%"));

    let bar = format_usage_bar(100.0, 10);
    assert!(bar.contains("██████████"));
    assert!(bar.contains("100%"));
}

#[test]
fn test_format_reset_time_past() {
    assert_eq!(format_reset_time("2020-01-01T00:00:00Z"), "now");
}

#[test]
fn test_format_reset_time_under_one_minute_rounds_up() {
    let timestamp = (chrono::Utc::now() + chrono::TimeDelta::seconds(30)).to_rfc3339();
    assert_eq!(format_reset_time(&timestamp), "1m");
}

#[test]
fn test_format_reset_time_uses_days_for_long_windows() {
    let timestamp =
        (chrono::Utc::now() + chrono::TimeDelta::hours(109) + chrono::TimeDelta::minutes(5))
            .to_rfc3339();
    assert_eq!(format_reset_time(&timestamp), "4d 13h");
}

#[path = "usage_tests/provider_reports.rs"]
mod provider_reports;

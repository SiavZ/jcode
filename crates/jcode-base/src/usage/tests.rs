// Purpose: Exercise targeted account requests, rollover, formatting and verified token rotation.
// Invariants: Keep active credentials stable during saved-account checks and separate masked email collisions.
// Outbound module/file tree:
// crates/jcode-base/src/usage/tests.rs
// ├── crates/jcode-base/src/auth/account_store/display.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-base/src/usage/accessors.rs
// ├── crates/jcode-base/src/usage/anthropic_reset.rs
// ├── crates/jcode-base/src/usage/cache.rs
// ├── crates/jcode-base/src/usage/credential_keys.rs
// ├── crates/jcode-base/src/usage/disk_cache.rs
// ├── crates/jcode-base/src/usage/display.rs
// ├── crates/jcode-base/src/usage/model.rs
// ├── crates/jcode-base/src/usage/model_scoped_tests.rs
// ├── crates/jcode-base/src/usage/provider_quota_tests.rs
// ├── crates/jcode-base/src/usage/recovery.rs
// ├── crates/jcode-base/src/usage/reports.rs
// ├── crates/jcode-base/src/usage/saved_accounts.rs
// ├── crates/jcode-base/src/usage/subscription_cases_1_tests.rs
// ├── crates/jcode-base/src/usage/tests/accounts.rs
// ├── crates/jcode-base/src/usage/tests/subscriptions.rs
// ├── crates/jcode-base/src/usage/tests/windows.rs
// ├── crates/jcode-base/src/usage/tests_additional_tests.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-usage-types/src/lib.rs
// ├── external: chrono [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// ├── external: tokio [test]
// └── external: uuid [test]
use super::*;

/// Querying a saved login must authenticate as that login without selecting it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn saved_account_usage_uses_target_headers_without_changing_active_account() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let _env_lock = crate::storage::lock_test_env();
    let dir = tempfile::tempdir().unwrap();
    struct Restore {
        home: Option<std::ffi::OsString>,
        active_override: Option<String>,
    }
    impl Drop for Restore {
        fn drop(&mut self) {
            auth::codex::set_active_account_override(self.active_override.take());
            match self.home.take() {
                Some(home) => crate::env::set_var("JCODE_HOME", home),
                None => crate::env::remove_var("JCODE_HOME"),
            }
        }
    }
    let _restore = Restore {
        home: jcode_env::var_os("JCODE_HOME"),
        active_override: auth::codex::get_active_account_override(),
    };
    crate::env::set_var("JCODE_HOME", dir.path());
    let nonce = uuid::Uuid::new_v4();
    let active_token = format!("usage-wrapper-active-{nonce}");
    let target_token = format!("usage-wrapper-target-{nonce}");
    let account = |label: &str, access: &str, identity: &str| auth::codex::OpenAiAccount {
        record_id: None,
        label: label.into(),
        access_token: access.into(),
        refresh_token: format!("refresh-{identity}"),
        id_token: None,
        account_id: Some(identity.into()),
        expires_at: Some(chrono::Utc::now().timestamp_millis() + 3_600_000),
        email: Some(format!("{identity}@example.com")),
    };
    let stored = auth::codex::JcodeOpenAiAuthFile {
        openai_accounts: vec![
            account("usage-active", &active_token, "active-identity"),
            account("usage-target", &target_token, "target-identity"),
        ],
        active_openai_account: Some("usage-active".into()),
    };
    auth::codex::save_auth_file(&stored).unwrap();
    auth::codex::set_active_account_override(Some("usage-active".into()));
    let stored_before = serde_json::to_value(auth::codex::load_auth_file().unwrap()).unwrap();
    assert_eq!(
        auth::codex::active_account_label().as_deref(),
        Some("usage-active")
    );
    assert_eq!(
        auth::codex::default_account_label().as_deref(),
        Some("usage-active")
    );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let _url_guard = override_openai_usage_url_for_tests(format!(
        "http://{}/wham/usage",
        listener.local_addr().unwrap()
    ));
    let request_task = tokio::spawn(async move {
        let (mut stream, _) = tokio::time::timeout(Duration::from_secs(5), listener.accept())
            .await
            .unwrap()
            .unwrap();
        let mut request = Vec::new();
        loop {
            let mut chunk = [0; 4096];
            let count = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut chunk))
                .await
                .unwrap()
                .unwrap();
            assert!(count > 0, "usage request ended before its headers");
            request.extend_from_slice(&chunk[..count]);
            if request.windows(4).any(|bytes| bytes == b"\r\n\r\n") {
                break;
            }
        }
        let body = serde_json::json!({
            "plan_type": "plus", "rate_limit": { "allowed": true,
                "primary_window": { "used_percent": 25.0, "reset_at": 4_000_000_000u64 },
                "secondary_window": { "used_percent": 75.0, "reset_at": 4_000_604_800u64 }
            }
        })
        .to_string();
        stream.write_all(format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()
        ).as_bytes()).await.unwrap();
        String::from_utf8(request).unwrap()
    });

    let report = tokio::time::timeout(
        Duration::from_secs(10),
        fetch_saved_account_usage("openai", "usage-target"),
    )
    .await
    .expect("saved-account usage fetch must finish");
    let request = request_task.await.unwrap();
    assert!(request.starts_with("GET /wham/usage HTTP/1.1\r\n"));
    let headers: Vec<_> = request.lines().map(str::to_ascii_lowercase).collect();
    assert!(headers.contains(&format!("authorization: bearer {target_token}")));
    assert!(headers.contains(&"chatgpt-account-id: target-identity".to_string()));
    assert!(!request.contains(&active_token));
    assert!(!headers.contains(&"chatgpt-account-id: active-identity".to_string()));
    assert!(report.error.is_none(), "{:?}", report.error);
    assert_eq!(report.limits.len(), 2);
    assert_eq!(report.limits[0].usage_percent, 25.0);
    assert_eq!(report.limits[1].usage_percent, 75.0);
    let confirmed =
        confirmed_available_at("openai", "usage-target").expect("live probe confirms recovery");
    let _cached_report = fetch_saved_account_usage("openai", "usage-target").await;
    assert_eq!(
        confirmed_available_at("openai", "usage-target"),
        Some(confirmed),
        "cached display data must not re-confirm recovery"
    );
    assert_eq!(
        report.oauth_source_key.as_deref(),
        Some("openai:oauth:usage-target")
    );
    assert!(
        !report
            .extra_info
            .iter()
            .any(|(_, value)| value == "usage-target")
    );
    assert_eq!(
        auth::codex::active_account_label().as_deref(),
        Some("usage-active")
    );
    assert_eq!(
        auth::codex::default_account_label().as_deref(),
        Some("usage-active")
    );
    assert_eq!(
        auth::codex::get_active_account_override().as_deref(),
        Some("usage-active")
    );
    assert_eq!(
        serde_json::to_value(auth::codex::load_auth_file().unwrap()).unwrap(),
        stored_before
    );
}

#[test]
fn openai_credits_keep_the_workspace_reading_separate_from_resets_and_limits() {
    let parsed = parse_openai_usage_payload(&serde_json::json!({
        "plan_type": "team",
        "rate_limit": {"allowed": false},
        "credits": {"balance": "123456.7890123", "has_credits": true, "unlimited": false,
                    "overage_limit_reached": false, "used_percent": 30},
        "rate_limit_reset_credits": {"available_count": 2},
        "spend_control": {"reached": false}
    }));
    assert!(parsed.hard_limit_reached);
    assert!(parsed.limits.is_empty());
    assert_eq!(parsed.available_reset_count, Some(2));
    let reading = parsed.credits.unwrap();
    assert_eq!(reading.label(), "Workspace credits");
    assert_eq!(reading.balance, Some(123456.7890123));
    assert_eq!(reading.display_value(), "123,456.79 remaining");
    assert_eq!(reading.spend_limit_reached, Some(false));
    assert!(chrono::DateTime::parse_from_rfc3339(&reading.observed_at).is_ok());
    let mut report = ProviderUsage {
        openai_credits: Some(reading.clone()),
        hard_limit_reached: true,
        ..Default::default()
    };
    let mut cached = openai_usage_data_from_provider_report(&report);
    assert!(cached.exhausted());
    let restore =
        |data: &OpenAIUsageData| provider_report_from_openai_usage_data("work".into(), data);
    assert_eq!(restore(&cached).openai_credits, Some(reading));
    cached.fetched_at = Some(Instant::now() - CACHE_DURATION - Duration::from_secs(1));
    assert!(restore(&cached).openai_credits.is_none());
    report.error = Some("unavailable".into());
    assert!(
        openai_usage_data_from_provider_report(&report)
            .openai_credits
            .is_none()
    );
}

#[test]
fn openai_credits_never_invent_zero_or_a_workspace_balance() {
    use serde_json::json;
    let read = |credits| {
        parse_openai_usage_payload(&json!({"plan_type":"plus", "credits": credits})).credits
    };
    assert!(read(json!(null)).is_none());
    assert!(read(json!({"balance":"NaN"})).is_none());
    for balance in [
        json!(null),
        json!(-1),
        json!(true),
        json!("NaN"),
        json!("1e999"),
        json!("not a number"),
    ] {
        let c = read(json!({"has_credits":true, "balance":balance})).unwrap();
        assert_eq!(c.label(), "Codex credits");
        assert_eq!(c.balance, None);
        assert_eq!(c.display_value(), "available · balance not reported");
    }
    for balance in [json!(0), json!("0.0000")] {
        let c = read(json!({"balance":balance})).unwrap();
        assert_eq!(c.balance, Some(0.0));
        assert_eq!(c.display_value(), "0.00 remaining");
    }
    assert_eq!(
        read(json!({"balance": 0.001})).unwrap().display_value(),
        "<0.01 remaining"
    );
    assert_eq!(
        read(json!({"unlimited":true, "balance":null}))
            .unwrap()
            .display_value(),
        "unlimited"
    );
    assert_eq!(
        read(json!({"balance":15.5, "overage_limit_reached":true}))
            .unwrap()
            .display_value(),
        "15.50 remaining · spending limit reached"
    );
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
fn test_anthropic_error_backoff_survives_expired_last_good_windows() {
    for (error, ttl) in [
        (
            "Usage API error (429 Too Many Requests)",
            RATE_LIMIT_BACKOFF,
        ),
        ("Usage probe timed out", ERROR_BACKOFF),
    ] {
        let mut data = UsageData {
            five_hour: 0.7,
            five_hour_resets_at: Some("2020-01-01T00:00:00Z".into()),
            model_scoped: vec![ModelScopedUsageWindow {
                model_name: "Fable".into(),
                utilization: 0.9,
                resets_at: Some("2020-01-01T00:00:00Z".into()),
            }],
            fetched_at: Some(Instant::now()),
            last_error: Some(error.into()),
            ..Default::default()
        };
        assert!(
            !data.is_stale(),
            "expired last-good data must not bypass error backoff"
        );
        let display = data.display_snapshot();
        assert_eq!(display.five_hour, 0.0);
        assert!(display.last_error.is_some());
        data.fetched_at = Some(Instant::now() - ttl - Duration::from_secs(1));
        assert!(data.is_stale(), "expired error backoff must allow retry");
        data.fetched_at = None;
        assert!(data.is_stale());
    }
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

mod accounts;
mod subscriptions;
mod windows;

#[path = "provider_quota_tests.rs"]
mod provider_quota_tests;

/// A token refresh for the same Claude login rotates its access token. The
/// login's cached usage and shared 429 backoff must follow it to the new key,
/// in memory and on disk, so the next check does not refetch as if it were a
/// new account.
#[test]
fn anthropic_usage_follows_a_token_refresh_of_the_same_login() {
    let _guard = crate::storage::lock_test_env();
    let dir = tempfile::tempdir().unwrap();
    let previous = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", dir.path());

    let label = "refresh-carry";
    let old_key = anthropic_usage_cache_key("sk-ant-oat01-before-refresh", Some(label));
    let new_key = anthropic_usage_cache_key("sk-ant-oat01-after-refresh", Some(label));
    let exhausted = UsageData {
        five_hour: 1.0,
        seven_day: 1.0,
        fetched_at: Some(Instant::now()),
        ..Default::default()
    };
    store_anthropic_usage(old_key.clone(), exhausted.clone());
    super::disk_cache::store_success(&old_key, &exhausted);
    super::accessors::set_active_usage_key(Some(old_key.clone()));

    carry_anthropic_usage_across_token_refresh(
        label,
        "sk-ant-oat01-before-refresh",
        "sk-ant-oat01-after-refresh",
    );

    let carried = cached_anthropic_usage(&new_key).expect("usage follows the refresh");
    assert_eq!(carried.five_hour, 1.0);
    assert!(cached_anthropic_usage(&old_key).is_none());
    assert!(super::disk_cache::fresh(&new_key).is_some());
    assert!(super::disk_cache::fresh(&old_key).is_none());

    // A relogin under the same label is a different account: nothing carries.
    let relogin_key = anthropic_usage_cache_key("sk-ant-oat01-other-account", Some(label));
    assert!(cached_anthropic_usage(&relogin_key).is_none());

    super::accessors::set_active_usage_key(None);
    invalidate_anthropic_usage_reset_state(Some(label));
    match previous {
        Some(value) => crate::env::set_var("JCODE_HOME", value),
        None => crate::env::remove_var("JCODE_HOME"),
    }
}

#[path = "model_scoped_tests.rs"]
mod model_scoped;

#[path = "tests_additional_tests.rs"]
mod additional_test_usage_data_default;

#[path = "subscription_cases_1_tests.rs"]
mod subscription_cases_1;
#[test]
fn masked_email_collisions_do_not_merge_usage() {
    let mut results = Vec::new();
    for (key, email) in [
        ("openai:oauth:openai-fox", "alice@example.org"),
        ("openai:oauth:openai-otter", "anne@example.org"),
    ] {
        let provider_name = openai_provider_display_name(Some(email), 2, false);
        assert_eq!(provider_name, "OpenAI - a***e@example.org");
        upsert_provider_usage(
            &mut results,
            ProviderUsage {
                provider_name,
                oauth_source_key: Some(key.into()),
                ..Default::default()
            },
        );
    }
    assert_eq!(results.len(), 2);
}

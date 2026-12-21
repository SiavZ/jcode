// Purpose: Verify alternate-account guidance, recency ordering and quota races during switches.
// Invariants: Never publish an old login’s report to a replacement credential.
// Outbound module/file tree:
// crates/jcode-base/src/usage/tests/accounts.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/provider_activity_oauth.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/subscription_catalog.rs
// ├── crates/jcode-base/src/usage/accessors.rs
// ├── crates/jcode-base/src/usage/accounts.rs
// ├── crates/jcode-base/src/usage/anthropic_reset.rs
// ├── crates/jcode-base/src/usage/cache.rs
// ├── crates/jcode-base/src/usage/credential_keys.rs
// ├── crates/jcode-base/src/usage/local_activity.rs
// ├── crates/jcode-base/src/usage/model.rs
// ├── crates/jcode-base/src/usage/reports.rs
// ├── crates/jcode-base/src/usage/snapshots.rs
// ├── crates/jcode-base/src/usage/tasks.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-usage-types/src/lib.rs
// ├── external: chrono [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[test]
fn test_account_usage_probe_prefers_best_available_alternative() {
    let probe = AccountUsageProbe {
        provider: MultiAccountProviderKind::OpenAI,
        current_label: "work".to_string(),
        accounts: vec![
            AccountUsageSnapshot {
                additional_windows: Vec::new(),
                label: "work".to_string(),
                email: Some("work@example.com".to_string()),
                exhausted: true,
                primary_label: None,
                five_hour_ratio: Some(1.0),
                secondary_label: None,
                seven_day_ratio: Some(1.0),
                five_hour_resets_at: None,
                seven_day_resets_at: None,
                resets_at: Some("2026-01-01T00:00:00Z".to_string()),
                error: None,
            },
            AccountUsageSnapshot {
                additional_windows: Vec::new(),
                label: "backup".to_string(),
                email: Some("backup@example.com".to_string()),
                exhausted: false,
                primary_label: None,
                five_hour_ratio: Some(0.45),
                secondary_label: None,
                seven_day_ratio: Some(0.10),
                five_hour_resets_at: None,
                seven_day_resets_at: None,
                resets_at: Some("2026-01-01T01:00:00Z".to_string()),
                error: None,
            },
            AccountUsageSnapshot {
                additional_windows: Vec::new(),
                label: "secondary".to_string(),
                email: Some("secondary@example.com".to_string()),
                exhausted: false,
                primary_label: None,
                five_hour_ratio: Some(0.70),
                secondary_label: None,
                seven_day_ratio: Some(0.20),
                five_hour_resets_at: None,
                seven_day_resets_at: None,
                resets_at: Some("2026-01-01T02:00:00Z".to_string()),
                error: None,
            },
        ],
    };

    let best = probe
        .best_available_alternative()
        .expect("expected alternative account");
    assert_eq!(best.label, "backup");

    let guidance = probe.switch_guidance().expect("expected switch guidance");
    assert!(guidance.contains("`backup`"));
    assert!(guidance.contains("/accounts openai switch backup"));
}

#[test]
fn saved_account_switch_guidance_uses_only_plural_command() {
    for (provider, expected) in [
        (
            MultiAccountProviderKind::Anthropic,
            "/accounts switch Research  Team",
        ),
        (
            MultiAccountProviderKind::OpenAI,
            "/accounts openai switch Research  Team",
        ),
    ] {
        assert_eq!(provider.switch_command("Research  Team"), expected);
    }
}

#[test]
fn test_account_usage_probe_detects_all_accounts_exhausted() {
    let probe = AccountUsageProbe {
        provider: MultiAccountProviderKind::Anthropic,
        current_label: "primary".to_string(),
        accounts: vec![
            AccountUsageSnapshot {
                additional_windows: Vec::new(),
                label: "primary".to_string(),
                email: None,
                exhausted: true,
                primary_label: None,
                five_hour_ratio: Some(1.0),
                secondary_label: None,
                seven_day_ratio: Some(1.0),
                five_hour_resets_at: None,
                seven_day_resets_at: None,
                resets_at: None,
                error: None,
            },
            AccountUsageSnapshot {
                additional_windows: Vec::new(),
                label: "backup".to_string(),
                email: None,
                exhausted: true,
                primary_label: None,
                five_hour_ratio: Some(1.0),
                secondary_label: None,
                seven_day_ratio: Some(1.0),
                five_hour_resets_at: None,
                seven_day_resets_at: None,
                resets_at: None,
                error: None,
            },
        ],
    };

    assert!(probe.current_exhausted());
    assert!(probe.all_accounts_exhausted());
    assert!(probe.best_available_alternative().is_none());
    assert!(probe.switch_guidance().is_none());
}

#[test]
fn test_reports_sort_most_recently_used_first() {
    let report = |name: &str, last_used: Option<u64>| ProviderUsage {
        provider_name: name.to_string(),
        last_used_unix_secs: last_used,
        ..Default::default()
    };

    let mut results = vec![
        report("Never Used B", None),
        report("Old", Some(100)),
        report("Never Used A", None),
        report("Recent", Some(2_000_000)),
    ];
    sort_reports_most_recent_first(&mut results);

    let names: Vec<&str> = results.iter().map(|r| r.provider_name.as_str()).collect();
    assert_eq!(names, ["Recent", "Old", "Never Used A", "Never Used B"]);
}

#[test]
fn test_activity_sweeper_skips_sources_with_dedicated_reports() {
    // Dual-auth surfaces are always reported by their own fetchers.
    assert!(activity_source_has_dedicated_report(
        "claude:oauth:claude-1"
    ));
    assert!(activity_source_has_dedicated_report("claude:api-key"));
    assert!(activity_source_has_dedicated_report(
        "openai:oauth:openai-1"
    ));
    assert!(activity_source_has_dedicated_report("openai:api-key"));
    // Unknown/uncovered sources fall through to the sweeper.
    assert!(!activity_source_has_dedicated_report("bedrock"));
    // The Jcode subscription has its own report once signed in.
    assert_eq!(
        activity_source_has_dedicated_report("jcode"),
        crate::subscription_catalog::configured_api_key().is_some()
    );
    assert!(!activity_source_has_dedicated_report(
        "some-custom-endpoint"
    ));
}

#[test]
fn attach_activity_refreshes_openai_oauth_totals_even_on_error() {
    let _lock = crate::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _home = jcode_env::EnvVarGuard::set("JCODE_HOME", home.path());
    let label = "test-usage-summary-no-account";
    let mut report = ProviderUsage {
        oauth_source_key: Some(format!("openai:oauth:{label}")),
        provider_name: "OpenAI".into(),
        error: Some("quota request unavailable".into()),
        extra_info: vec![("Plan".into(), "Plus".into())],
        ..Default::default()
    };
    let expected = crate::provider_activity::openai_oauth_usage_summary(label);
    assert!(!expected.is_empty());
    for (key, _) in &expected {
        report
            .extra_info
            .push((key.clone(), "stale cached value".into()));
    }
    for _ in 0..2 {
        local_activity::Snapshot::read().attach(&mut report);
        for row in &expected {
            assert!(report.extra_info.contains(row));
            assert_eq!(
                report
                    .extra_info
                    .iter()
                    .filter(|(key, _)| key == &row.0)
                    .count(),
                1
            );
        }
        assert!(report.oauth_source_key.as_deref().unwrap().ends_with(label));
        assert!(!report.extra_info.iter().any(|(_, value)| value == label));
        assert!(report.extra_info.contains(&("Plan".into(), "Plus".into())));
        assert!(report.error.is_some());
    }
    let mut api_report = sourced(ProviderUsage::default(), "openai:api:test-key");
    local_activity::Snapshot::read().attach(&mut api_report);
    assert!(
        !api_report
            .extra_info
            .iter()
            .any(|(key, _)| key == "Account label")
    );
}

/// A same-label relogin (e.g. `jcode login --provider claude` reusing
/// "default" for a different Claude account) must not inherit the old
/// account's cached usage or its shared 429 backoff.
#[test]
fn anthropic_usage_cache_key_changes_when_same_label_holds_new_token() {
    let old = anthropic_usage_cache_key("sk-ant-oat01-old-account-token", Some("default"));
    let new = anthropic_usage_cache_key("sk-ant-oat01-new-account-token", Some("default"));
    assert_ne!(old, new, "new account must not reuse old account's usage");
    assert_eq!(
        old,
        anthropic_usage_cache_key("sk-ant-oat01-old-account-token", Some("default")),
        "same credential keeps one key so cross-process backoff still applies"
    );
}

#[test]
fn anthropic_usage_invalidate_by_label_clears_every_token_for_that_label() {
    let _guard = crate::storage::lock_test_env();
    let dir = tempfile::tempdir().unwrap();
    let previous = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", dir.path());
    let key = anthropic_usage_cache_key("sk-ant-oat01-some-token", Some("work"));
    update_anthropic_usage_credentials([("work", "sk-ant-oat01-some-token")].into_iter());
    let unrelated = anthropic_usage_cache_key("sk-ant-oat01-other-token", Some("other"));
    store_anthropic_usage(
        unrelated.clone(),
        UsageData {
            fetched_at: Some(Instant::now()),
            ..Default::default()
        },
    );
    store_anthropic_usage(
        key.clone(),
        UsageData {
            five_hour: 1.0,
            seven_day: 1.0,
            fetched_at: Some(Instant::now()),
            ..Default::default()
        },
    );
    assert!(cached_anthropic_usage(&key).is_some());
    invalidate_anthropic_usage_reset_state(Some("work"));
    assert!(cached_anthropic_usage(&key).is_none());
    assert!(cached_anthropic_usage(&unrelated).is_some());
    match previous {
        Some(value) => crate::env::set_var("JCODE_HOME", value),
        None => crate::env::remove_var("JCODE_HOME"),
    }
}

/// The per-request Claude precheck must not reject a prompt with the OLD
/// account's exhausted usage after the same label now holds a new login.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn active_usage_snapshot_is_dropped_after_same_label_relogin() {
    let _guard = crate::storage::lock_test_env();
    let dir = tempfile::tempdir().unwrap();
    let previous = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", dir.path());
    crate::auth::claude::set_active_account_override(None);
    let far_future = chrono::Utc::now().timestamp_millis() + 3_600_000;
    let account = |label: &str, access: &str| crate::auth::claude::AnthropicAccount {
        record_id: None,
        label: label.to_string(),
        access: access.to_string(),
        refresh: format!("{access}-refresh"),
        expires: far_future,
        email: None,
        subscription_type: Some("max".to_string()),
        scopes: vec!["user:inference".to_string()],
    };
    let label =
        crate::auth::claude::upsert_account(account("default", "sk-ant-oat01-exhausted-old"))
            .unwrap();
    let old_key = anthropic_usage_cache_key("sk-ant-oat01-exhausted-old", Some(&label));
    set_active_usage_for_tests(
        UsageData {
            five_hour: 1.0,
            seven_day: 1.0,
            fetched_at: Some(Instant::now()),
            ..Default::default()
        },
        Some(old_key),
    )
    .await;
    assert!(active_claude_usage_exhausted_sync());

    // Re-login: same label, different Claude account.
    crate::auth::claude::upsert_account(account(&label, "sk-ant-oat01-fresh-new")).unwrap();
    assert!(
        !active_claude_usage_exhausted_sync(),
        "old account's exhausted usage must not gate the new login"
    );

    set_active_usage_for_tests(UsageData::default(), None).await;
    match previous {
        Some(value) => crate::env::set_var("JCODE_HOME", value),
        None => crate::env::remove_var("JCODE_HOME"),
    }
}

/// A Claude usage fetch that finishes after an account switch must keep the
/// report under the account that produced it and must not mark the newly
/// active login as exhausted.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn usage_report_finishing_after_account_switch_keeps_old_account_key() {
    let _guard = crate::storage::lock_test_env();
    let dir = tempfile::tempdir().unwrap();
    let previous = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", dir.path());
    crate::auth::claude::set_active_account_override(None);
    let far_future = chrono::Utc::now().timestamp_millis() + 3_600_000;
    let account = |label: &str, access: &str| crate::auth::claude::AnthropicAccount {
        record_id: None,
        label: label.to_string(),
        access: access.to_string(),
        refresh: format!("{access}-refresh"),
        expires: far_future,
        email: None,
        subscription_type: Some("max".to_string()),
        scopes: vec!["user:inference".to_string()],
    };
    let old_label =
        crate::auth::claude::upsert_account(account("old", "sk-ant-oat01-switch-old")).unwrap();
    crate::auth::claude::set_active_account(&old_label).unwrap();
    let old_key = anthropic_usage_cache_key("sk-ant-oat01-switch-old", Some(&old_label));
    set_active_usage_for_tests(UsageData::default(), None).await;

    // The fetch starts for the old account...
    let fetched_for = accessors::current_anthropic_usage_key();
    assert_eq!(fetched_for.as_deref(), Some(old_key.as_str()));

    // ...the user switches accounts while it is in flight...
    let new_label =
        crate::auth::claude::upsert_account(account("new", "sk-ant-oat01-switch-new")).unwrap();
    crate::auth::claude::set_active_account(&new_label).unwrap();
    let new_key = anthropic_usage_cache_key("sk-ant-oat01-switch-new", Some(&new_label));

    // ...and the old account's exhausted report lands afterwards.
    let exhausted = ProviderUsage {
        provider_name: "Anthropic (Claude)".to_string(),
        limits: vec![
            UsageLimit {
                name: "5-hour window".to_string(),
                usage_percent: 100.0,
                resets_at: None,
            },
            UsageLimit {
                name: "7-day window".to_string(),
                usage_percent: 100.0,
                resets_at: None,
            },
        ],
        ..Default::default()
    };
    // The credential-scoped fetch stores quota before advisory aggregate publication.
    store_anthropic_usage(old_key.clone(), usage_data_from_provider_report(&exhausted));
    sync_active_anthropic_usage_from_reports(&[exhausted], fetched_for).await;

    assert!(
        cached_anthropic_usage(&new_key).is_none(),
        "old account's report must not be stored under the new login's key"
    );
    assert!(
        cached_anthropic_usage(&old_key).is_some_and(|data| data.five_hour >= 0.99),
        "report must be stored under the account that produced it"
    );
    assert!(
        !active_claude_usage_exhausted_sync(),
        "new login must not be rejected by the old account's usage"
    );

    set_active_usage_for_tests(UsageData::default(), None).await;
    crate::auth::claude::set_active_account_override(None);
    match previous {
        Some(value) => crate::env::set_var("JCODE_HOME", value),
        None => crate::env::remove_var("JCODE_HOME"),
    }
}

/// The usage tasks pick the active Claude account while they are enqueued.
/// If the user switches accounts in that window, the fetched report may belong
/// to either login, so it must not be tied to the key captured before.
#[test]
fn account_switch_while_enqueueing_usage_does_not_tie_report_to_old_key() {
    let _guard = crate::storage::lock_test_env();
    let dir = tempfile::tempdir().unwrap();
    let previous = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", dir.path());
    crate::auth::claude::set_active_account_override(None);
    let far_future = chrono::Utc::now().timestamp_millis() + 3_600_000;
    let account = |label: &str, access: &str| crate::auth::claude::AnthropicAccount {
        record_id: None,
        label: label.to_string(),
        access: access.to_string(),
        refresh: format!("{access}-refresh"),
        expires: far_future,
        email: None,
        subscription_type: Some("max".to_string()),
        scopes: vec!["user:inference".to_string()],
    };
    let first =
        crate::auth::claude::upsert_account(account("first", "sk-ant-oat01-enqueue-a")).unwrap();
    let second =
        crate::auth::claude::upsert_account(account("second", "sk-ant-oat01-enqueue-b")).unwrap();
    crate::auth::claude::set_active_account(&first).unwrap();

    // No switch: the key is the active login's key.
    let (_, key) = enqueue_with_stable_anthropic_key(|| 1);
    assert_eq!(
        key,
        Some(anthropic_usage_cache_key(
            "sk-ant-oat01-enqueue-a",
            Some(&first)
        ))
    );

    // A switch while the tasks are being enqueued: no key, so the report is
    // neither stored under the first account nor applied as active usage.
    let (_, key) = enqueue_with_stable_anthropic_key(|| {
        crate::auth::claude::set_active_account(&second).unwrap();
        1
    });
    assert_eq!(
        key, None,
        "report must not be tied to the key captured before the switch"
    );

    crate::auth::claude::set_active_account_override(None);
    match previous {
        Some(value) => crate::env::set_var("JCODE_HOME", value),
        None => crate::env::remove_var("JCODE_HOME"),
    }
}

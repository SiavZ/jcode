// Purpose: Check that cached reports refresh their local spend rows without a new quota request.
// Invariants: Local spend is never shown as subscription quota.
// Outbound module/file tree:
// crates/jcode-base/src/usage/local_activity/tests.rs
// ├── crates/jcode-base/src/provider_activity.rs
// ├── crates/jcode-base/src/provider_activity_oauth.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-base/src/usage/accessors.rs
// ├── crates/jcode-base/src/usage/local_activity.rs
// ├── crates/jcode-base/src/usage/reports.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-usage-types/src/lib.rs
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

struct RestoreCache(Option<ProviderUsageCache>);

impl RestoreCache {
    /// Call it once the test's home is set. Seeing the login of that home now
    /// keeps a login an earlier test left from clearing the cache mid-test.
    fn take() -> Self {
        accessors::current_anthropic_usage_key();
        Self(PROVIDER_USAGE_CACHE.lock().unwrap().take())
    }
}

impl Drop for RestoreCache {
    fn drop(&mut self) {
        *PROVIDER_USAGE_CACHE.lock().unwrap() = self.0.take();
    }
}

#[test]
fn cached_spend_refreshes_by_key_without_repolling_or_repeating_rows() {
    let _lock = crate::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _home = jcode_env::EnvVarGuard::set("JCODE_HOME", home.path());
    let _restore = RestoreCache::take();
    // An earlier test can leave its login selected.
    credential_keys::observe_selected_key(Some("token:an earlier test"));
    accessors::current_anthropic_usage_key();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let fetched_at = Instant::now() - Duration::from_secs(180);
    let reports = ["claude:api-key", "openai-compatible:other"]
        .into_iter()
        .map(|key| ProviderUsage {
            oauth_source_key: Some(key.into()),
            provider_name: "Shared display name".into(),
            last_used_unix_secs: Some(1),
            error: Some("Usage API error (429)".into()),
            extra_info: vec![
                ("Key status".into(), "valid".into()),
                (SPEND_LABEL.into(), "stale".into()),
                (SPEND_LABEL.into(), "duplicate".into()),
                ("Last used".into(), "long ago".into()),
            ],
            ..Default::default()
        })
        .collect();
    *PROVIDER_USAGE_CACHE.lock().unwrap() = Some(ProviderUsageCache {
        home: home.path().to_owned(),
        fetched_at,
        reports,
    });
    let other = tempfile::tempdir().unwrap();
    assert!(cached_provider_reports(Some(other.path())).0.is_empty());
    let fetch = || {
        let mut updates = Vec::new();
        let reports = runtime.block_on(fetch_all_provider_usage_progressive(|update| {
            updates.push(update)
        }));
        assert_eq!(updates.len(), 1);
        assert!(updates[0].done && updates[0].from_cache);
        reports
    };
    for report in fetch() {
        assert_eq!(report.extra_info, [("Key status".into(), "valid".into())]);
        assert!(report.last_used_unix_secs.is_none());
    }
    provider_activity::record_spend("claude:api-key", 0.0001);
    provider_activity::record_unpriced_spend("claude:api-key");
    provider_activity::record_unpriced_spend("openai-compatible:other");
    provider_activity::record_spend("openai:api-key", 1.25);
    provider_activity::record_use("openai:oauth:absent-login");
    for _ in 0..2 {
        let reports = fetch();
        assert_eq!(reports.len(), 3);
        for report in reports {
            let local: Vec<_> = report
                .extra_info
                .iter()
                .filter(|(key, _)| is_local_usage_detail(key))
                .collect();
            assert_eq!(local.len(), 2);
            assert_eq!(local[0].0, SPEND_LABEL);
            assert_eq!(local[1].0, "Last used");
            assert!(report.last_used_unix_secs.is_some());
            let expected = match report_key(&report) {
                "claude:api-key" => "<$0.01 + unknown cost (1 unpriced)",
                "openai-compatible:other" => "cost unknown (1 unpriced)",
                "openai:api-key" => "$1.25",
                other => panic!("unexpected activity card: {other}"),
            };
            assert_eq!(local[0].1.matches(expected).count(), 3);
            assert!(!local[0].1.contains("$0.00"));
            if report_key(&report) != "openai:api-key" {
                assert_eq!(report.error.as_deref(), Some("Usage API error (429)"));
                assert!(
                    report
                        .extra_info
                        .contains(&("Key status".into(), "valid".into()))
                );
            }
        }
    }
    let path = home.path().join("provider_activity.json");
    std::fs::write(&path, r#"{"entries":{}}"#).unwrap();
    let cleared = fetch();
    assert_eq!(cleared.len(), 2);
    assert!(
        cleared
            .iter()
            .all(|report| report.last_used_unix_secs.is_none() && report.extra_info.len() == 1)
    );
    std::fs::write(&path, "corrupt").unwrap();
    std::fs::write(path.with_extension("bak"), "corrupt").unwrap();
    let unreadable = fetch();
    assert_eq!(unreadable.len(), 2);
    for report in unreadable {
        assert!(report.last_used_unix_secs.is_none());
        assert_eq!(report.error.as_deref(), Some("Usage API error (429)"));
        assert_eq!(
            report.extra_info,
            [
                ("Key status".into(), "valid".into()),
                (SPEND_LABEL.into(), "Unavailable (unreadable ledger)".into()),
            ]
        );
    }
    let cache = PROVIDER_USAGE_CACHE.lock().unwrap();
    let cache = cache.as_ref().unwrap();
    assert_eq!(cache.fetched_at, fetched_at);
    assert_eq!(cache.reports.len(), 2);
}

#[test]
fn partial_coverage_formats_each_window_independently() {
    let spend = ProviderSpend {
        month_usd: 0.0001,
        all_time_usd: 12.5,
        all_time_unpriced_requests: 2,
        ..Default::default()
    };
    assert_eq!(
        format_spend(&spend),
        "$0.00 today · <$0.01 this month · $12.50 + unknown cost (2 unpriced) all-time (est.)"
    );
    assert_eq!(window_cost(0.01, 0), "$0.01");
    assert!(!is_local_usage_detail("Balance"));
}

#[test]
fn local_spend_is_not_subscription_quota_or_oauth_usage() {
    for source_key in [
        "openai-compatible:kimi",
        "openai-compatible:muse-subscription",
        "openai-compatible:zai",
        "jcode",
        "copilot",
    ] {
        let mut store = ProviderActivityStore::default();
        let entry = store.entries.entry(source_key.into()).or_default();
        entry.spend = Some(ProviderSpend {
            all_time_usd: 99.0,
            ..Default::default()
        });
        entry.last_used_unix_secs = Some(1);
        let mut report = sourced(ProviderUsage::default(), source_key);
        if source_key == "openai-compatible:zai" {
            report.limits.push(UsageLimit {
                name: "Weekly".into(),
                usage_percent: 5.0,
                resets_at: None,
            });
        }
        Snapshot(Some(store)).attach(&mut report);
        assert_eq!(report.extra_info.len(), 1);
        assert_eq!(report.extra_info[0].0, "Last used");
    }
    let _lock = crate::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _home = jcode_env::EnvVarGuard::set("JCODE_HOME", home.path());
    let mut api = sourced(ProviderUsage::default(), "claude:api-key");
    api.provider_name = "Anthropic API key".into();
    let mut openai = sourced(ProviderUsage::default(), "openai:api-key");
    openai.provider_name = "OpenAI (ChatGPT)".into();
    let reports = [api, openai];
    assert!(active_anthropic_usage_report(&reports).is_none());
    assert!(active_openai_usage_report(&reports).is_none());
}

#[test]
fn cached_oauth_reports_refresh_local_totals_without_refetching_quota() {
    let _lock = crate::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _home = jcode_env::EnvVarGuard::set("JCODE_HOME", home.path());
    let _restore = RestoreCache::take();
    accessors::current_anthropic_usage_key();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    for rate_limited in [false, true] {
        let label = if rate_limited {
            "backoff-account"
        } else {
            "fresh-account"
        };
        let error = rate_limited.then(|| "Usage API error (429)".to_string());
        let reports = vec![
            ProviderUsage {
                oauth_source_key: Some(format!("claude:oauth:{label}")),
                provider_name: "Anthropic - account".into(),
                error: error.clone(),
                ..Default::default()
            },
            ProviderUsage {
                oauth_source_key: Some(format!("openai:oauth:{label}")),
                provider_name: "OpenAI - account".into(),
                error: error.clone(),
                ..Default::default()
            },
            ProviderUsage {
                provider_name: "Anthropic API key".into(),
                extra_info: vec![("Local spend (this machine)".into(), "$12.00".into())],
                error: error.clone(),
                ..Default::default()
            },
        ];
        // A rate-limited report stays cached beyond the normal two-minute
        // TTL. Local totals must still refresh during that longer backoff.
        let fetched_at = Instant::now()
            - if rate_limited {
                Duration::from_secs(180)
            } else {
                Duration::ZERO
            };
        *PROVIDER_USAGE_CACHE.lock().unwrap() = Some(ProviderUsageCache {
            home: home.path().to_owned(),
            fetched_at,
            reports,
        });
        let initial = runtime.block_on(fetch_all_provider_usage());
        assert!(
            initial[0]
                .extra_info
                .iter()
                .any(|(key, value)| key == "Today" && value == "No recorded usage")
        );

        crate::provider_activity::record_anthropic_oauth_usage(
            label,
            "claude-sonnet-4-6",
            Some(100),
            Some(20),
            Some(40),
            Some(30),
            None,
            Some(10),
            Some(20),
        );
        crate::provider_activity::record_openai_oauth_usage(
            label,
            "gpt-5.5",
            None,
            Some(100),
            Some(20),
            Some(40),
        );
        crate::provider_activity::record_use(&format!("claude:oauth:{label}"));
        for _ in 0..2 {
            let mut updates = Vec::new();
            let refreshed = runtime.block_on(fetch_all_provider_usage_progressive(|update| {
                updates.push(update)
            }));
            assert_eq!(updates.len(), 1);
            assert!(updates[0].from_cache && updates[0].done);
            assert_eq!(refreshed.len(), 3);
            for report in &refreshed {
                assert_eq!(report.error, error);
                if report.provider_name == "Anthropic API key" {
                    assert_eq!(
                        report.extra_info,
                        vec![("Local spend (this machine)".into(), "$12.00".into())]
                    );
                    continue;
                }
                let expected = if report.provider_name.starts_with("Anthropic") {
                    crate::provider_activity::anthropic_oauth_usage_summary(label)
                } else {
                    crate::provider_activity::openai_oauth_usage_summary(label)
                };
                for row in expected {
                    assert_ne!(row.1, "No recorded usage");
                    assert!(report.extra_info.contains(&row));
                    assert_eq!(
                        report
                            .extra_info
                            .iter()
                            .filter(|(key, _)| key == &row.0)
                            .count(),
                        1
                    );
                }
            }
            assert_eq!(refreshed[0].provider_name, "Anthropic - account");
            assert_eq!(
                refreshed[0]
                    .extra_info
                    .iter()
                    .filter(|(key, _)| key == "Last used")
                    .count(),
                1
            );
        }
        // Refresh does not advance quota-cache timestamps or persist a
        // local snapshot into the cache: the next read reloads the ledger.
        assert_eq!(
            PROVIDER_USAGE_CACHE
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .fetched_at,
            fetched_at
        );
    }
}

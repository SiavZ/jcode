// Purpose: Exercise retry floors, expiry, last-good provenance and restart behavior.
// Invariants: Preserve provider deadlines across successful probes and allow retry after expiry.
// Outbound module/file tree:
// crates/jcode-base/src/usage/disk_cache/tests/deadlines.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/usage/disk_cache.rs
// ├── crates/jcode-base/src/usage/disk_cache/tests.rs
// ├── crates/jcode-base/src/usage/disk_cache/transfer.rs
// ├── crates/jcode-base/src/usage/flight.rs
// ├── crates/jcode-base/src/usage/model.rs
// ├── crates/jcode-base/src/usage/snapshots.rs
// ├── external: chrono [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

#[test]
fn equal_timestamp_failure_takes_precedence_over_success() {
    with_home(|| {
        let at = now_ms();
        let map = HashMap::from([(
            "label:equal".to_string(),
            Entry {
                last_good: Some(Snapshot {
                    fetched_unix_ms: at,
                    ..Default::default()
                }),
                error: Some("Usage API error (429 Too Many Requests)".into()),
                error_unix_ms: Some(at),
                ..Default::default()
            },
        )]);
        crate::storage::write_json_secret(&path().unwrap(), &map).unwrap();
        assert!(
            fresh("label:equal")
                .unwrap()
                .last_error
                .unwrap()
                .contains("429")
        );
    });
}

#[test]
fn routing_hydration_only_imports_recent_saved_last_good_samples() {
    with_home(|| {
        let mut good = sample();
        good.seven_day = 1.0;
        good.seven_day_resets_at = Some("2999-01-01T00:00:00Z".into());
        for key in [
            "label:routing-dated",
            "label:routing-old",
            "label:default",
            "label:",
            "token:external",
        ] {
            store_success(key, &good);
        }
        update("label:routing-dated", |entry| {
            entry.last_good.as_mut().unwrap().fetched_unix_ms -= 3_600_000;
        });
        update("label:routing-old", |entry| {
            entry.last_good.as_mut().unwrap().fetched_unix_ms -= 86_401_000;
        });
        store_error_with_hint("label:routing-dated", "Usage API error (429)", Some("7200"));
        store_error("label:routing-error-only", "Usage API error (401)");
        let imported = saved_account_last_good();
        assert_eq!(imported.len(), 1);
        let usage = &imported["label:routing-dated"];
        assert_eq!(usage.seven_day, 1.0);
        assert!(usage.last_success_at.unwrap().elapsed() >= Duration::from_secs(3600));
        assert!(usage.last_error.as_deref().unwrap().contains("429"));
        assert!(
            usage.refresh_after.unwrap().duration_since(Instant::now()) > Duration::from_secs(7198)
        );
    });
}

#[test]
fn anthropic_normal_polling_is_fifteen_minutes_and_openai_stays_five() {
    let at = Instant::now() - Duration::from_secs(600);
    let anthropic = UsageData {
        fetched_at: Some(at),
        ..Default::default()
    };
    let openai = crate::usage::OpenAIUsageData {
        fetched_at: Some(at),
        ..Default::default()
    };
    assert!(!anthropic.is_stale());
    assert!(openai.is_stale());
}

#[test]
fn new_credentials_clear_auth_errors_but_not_inherited_rate_limit_deadlines() {
    with_home(|| {
        let key = "label:relogin-policy:credential";
        let unrelated = "label:relogin-policy-other:credential";
        store_error(unrelated, "Usage API error (401)");
        store_error_with_hint(key, "Usage API error (429)", Some("3600"));
        let deadline = load()[key].retry_not_before_ms;
        store_error(key, "Usage API error (401)");
        clear_auth_failure("label:relogin-policy");
        assert!(load()[unrelated].error.is_some());
        let entry = load().remove(key).unwrap();
        assert_eq!(entry.retry_not_before_ms, deadline);
        assert_eq!(entry.adaptive_interval_secs, 1800);
        assert!(entry.error.is_none());
        assert!(fresh(key).is_some());

        let key = "label:relogin-auth-only";
        store_success(key, &sample());
        store_error(key, "Usage API error (401)");
        clear_auth_failure(key);
        assert!(fresh(key).is_none());
        assert!(
            load()
                .get(key)
                .is_none_or(|entry| entry.last_good.is_none())
        );
    });
}

#[test]
fn slowdown_survives_success_and_restart_with_matching_ram_deadline() {
    with_home(|| {
        let key = "label:adaptive";
        store_error(key, "429");
        assert_eq!(load()[key].adaptive_interval_secs, 1800);
        let ram = store_success(key, &sample());
        let disk = fresh(key).unwrap();
        assert!(ram.last_error.is_none());
        assert!(ram.last_success_at.is_some());
        let remaining = ram.refresh_after.unwrap().duration_since(Instant::now());
        assert!(remaining > Duration::from_secs(1798));
        assert!(remaining <= Duration::from_secs(1800));
        assert!(
            ram.refresh_after
                .unwrap()
                .max(disk.refresh_after.unwrap())
                .duration_since(ram.refresh_after.unwrap().min(disk.refresh_after.unwrap()))
                < Duration::from_millis(20)
        );
        store_error(key, "429");
        assert_eq!(load()[key].adaptive_interval_secs, 3600);
        store_success(key, &sample());
        store_error(key, "429");
        assert_eq!(load()[key].adaptive_interval_secs, 3600);
    });
}

#[test]
fn retry_hints_respect_policy_floor_and_can_extend_beyond_adaptive_cap() {
    with_home(|| {
        for hint in ["0", "62", "garbage", "-1", "1.5", "18446744073709551615"] {
            let key = format!("label:hint-{hint}");
            let ram = store_error_with_hint(&key, "429", Some(hint));
            let left = ram.refresh_after.unwrap().duration_since(Instant::now());
            assert!(left > Duration::from_secs(1798), "hint {hint}");
            assert!(left <= Duration::from_secs(1800), "hint {hint}");
            let disk = fresh(&key).unwrap();
            assert!(
                ram.refresh_after
                    .unwrap()
                    .max(disk.refresh_after.unwrap())
                    .duration_since(ram.refresh_after.unwrap().min(disk.refresh_after.unwrap()))
                    < Duration::from_millis(20)
            );
        }
        let now = now_ms();
        assert_eq!(retry_after_ms("62", now), Some(now + 62_000));
        let future = chrono::DateTime::from_timestamp_millis(now + 7_200_000).unwrap();
        let hint = future.format("%a, %d %b %Y %H:%M:%S GMT").to_string();
        let date_ms = retry_after_ms(&hint, now).unwrap();
        assert!((7_199_000..=7_200_000).contains(&(date_ms - now)));
        let data = store_error_with_hint("label:date", "429", Some(&hint));
        assert!(
            data.refresh_after.unwrap().duration_since(Instant::now()) > Duration::from_secs(7198)
        );
        store_success("label:date", &sample());
        assert!(
            fresh("label:date")
                .unwrap()
                .refresh_after
                .unwrap()
                .duration_since(Instant::now())
                > Duration::from_secs(7198)
        );
        for invalid in [
            "",
            "yesterday",
            "-62",
            "0.1",
            "999999999999999999999999",
            "Sun, 18 Oct 2020 00:15:00 GMT",
            "62\nInjected",
        ] {
            assert!(retry_after_ms(invalid, now).is_none(), "{invalid}");
        }
    });
}

#[test]
fn reset_and_expired_windows_never_bypass_provider_deadline() {
    with_home(|| {
        let key = "label:reset";
        let mut data = sample();
        data.five_hour_resets_at = Some("2020-01-01T00:00:00Z".into());
        let ram = store_success(key, &data);
        assert!(!ram.is_stale());
        assert!(!fresh(key).unwrap().is_stale());
        let before = load()[key].last_good.as_ref().unwrap().fetched_unix_ms + 900_000;
        invalidate(|candidate| candidate == key);
        assert_eq!(load()[key].retry_not_before_ms, Some(before));
        let cleared = fresh(key).unwrap();
        assert!(!cleared.is_stale());
        assert!(cleared.last_error.is_some());
        assert!(cleared.last_success_at.is_none());
        assert_eq!(cleared.five_hour, 0.0);
    });
}

#[test]
fn legacy_rate_limit_history_is_retained_after_success() {
    with_home(|| {
        let key = "label:legacy";
        let entry: Entry = serde_json::from_value(serde_json::json!({
            "last_good": null,
            "error": "429",
            "error_unix_ms": now_ms()
        }))
        .unwrap();
        crate::storage::write_json_secret(&path().unwrap(), &HashMap::from([(key, entry)]))
            .unwrap();
        assert!(!fresh(key).unwrap().is_stale());
        store_success(key, &sample());
        assert_eq!(load()[key].adaptive_interval_secs, 1800);
    });
}

#[test]
fn old_good_provenance_is_not_resurrected_by_a_long_retry_hint() {
    with_home(|| {
        let key = "label:old-good";
        store_success(key, &sample());
        update(key, |entry| {
            entry.last_good.as_mut().unwrap().fetched_unix_ms -= 86_401_000
        });
        let data = store_error_with_hint(key, "429", Some("100000"));
        assert!(data.last_success_at.is_none());
        assert_eq!(data.five_hour, 0.0);
        assert!(data.last_error.is_some());
    });
}

#[test]
fn success_is_shared_and_rate_limit_keeps_last_good_limits() {
    with_home(|| {
        assert!(fresh("label:a").is_none());
        store_success("label:a", &sample());
        let shared = fresh("label:a").unwrap();
        assert_eq!(shared.five_hour, 0.4);
        assert!(shared.last_error.is_none());

        store_error("label:a", "Usage API error (429 Too Many Requests)");
        let throttled = fresh("label:a").expect("backoff is shared");
        assert_eq!(throttled.five_hour, 0.4);
        assert!(
            throttled
                .last_error
                .as_deref()
                .is_some_and(|error| error.contains("429"))
        );
        // The backoff timestamp, rather than the old successful fetch,
        // is used for retry timing. The returned data must still signal
        // that the displayed limits were not freshly confirmed.
        assert!(throttled.fetched_at.unwrap().elapsed() < Duration::from_secs(1));
        assert_eq!(last_good("label:a").unwrap().seven_day, 0.2);
    });
}

#[test]
fn errors_without_data_back_off_and_invalidate_preserves_cooldown() {
    with_home(|| {
        store_error("label:b", "Usage API error (429 Too Many Requests)");
        let throttled = fresh("label:b").unwrap();
        assert!(throttled.last_error.unwrap().contains("429"));
        invalidate(|key| key == "label:b");
        assert!(
            fresh("label:b")
                .unwrap()
                .last_error
                .unwrap()
                .contains("429")
        );
    });
}

#[test]
fn expired_backoff_allows_one_new_probe_and_failure_keeps_limits_unknown() {
    with_home(|| {
        let key = "label:expired-backoff-fixture";
        let map = HashMap::from([(
            key.to_string(),
            Entry {
                last_good: Some(Snapshot {
                    fetched_unix_ms: now_ms() - 1_000_000,
                    five_hour: 0.4,
                    ..Default::default()
                }),
                error: Some("Usage API error (429 Too Many Requests)".into()),
                error_unix_ms: Some(now_ms() - 901_000),
                ..Default::default()
            },
        )]);
        crate::storage::write_json_secret(&path().unwrap(), &map).unwrap();
        assert!(fresh(key).is_none());
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let data = crate::usage::flight::fetch(key.into(), || async {
                crate::usage::cache_anthropic_usage_failure(
                    key.into(),
                    "Usage API error (429 Too Many Requests)".into(),
                )
            })
            .await
            .unwrap();
            assert_eq!(data.five_hour, 0.4);
            let snapshot =
                crate::usage::anthropic_snapshot_from_usage("fixture".into(), None, &data);
            assert!(snapshot.error.is_some());
            assert_eq!(snapshot.five_hour_ratio, None);
            assert!(!snapshot.exhausted);
            crate::usage::flight::fetch(key.into(), || async {
                panic!("renewed backoff must be reused")
            })
            .await
            .unwrap();
        });
    });
}

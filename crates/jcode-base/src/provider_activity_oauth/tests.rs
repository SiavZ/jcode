// Purpose: Exercise equivalent pricing, calendar boundaries and concurrent subscription writers.
// Invariants: Keep unpriced tokens visible and reject overwrites of malformed ledgers.
// Outbound module/file tree:
// crates/jcode-base/src/provider_activity_oauth/tests.rs
// ├── crates/jcode-base/src/provider_activity_oauth.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: chrono [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tempfile [test]
use super::*;
use chrono::TimeZone;

fn priced_usage(
    model: &str,
    tier: Option<&str>,
    input: Option<u64>,
    output: Option<u64>,
    cached: Option<u64>,
) -> Totals {
    openai_priced_usage(model, tier, input, output, cached, None)
}

#[test]
fn openai_writes_replace_fresh_input_and_survive_aggregation() {
    let usage = openai_priced_usage(
        "gpt-6.3-astra",
        None,
        Some(100_000),
        Some(2_000),
        Some(80_000),
        Some(15_000),
    );
    assert_eq!(
        (usage.input, usage.cached, usage.cache_creation),
        (100_000, 80_000, 15_000)
    );
    assert!((usage.known_usd - 0.302).abs() < 1e-10);
    assert_eq!(usage.unpriced_requests, 0);
    let invalid = openai_priced_usage(
        "gpt-6.2-astra",
        None,
        Some(100),
        Some(10),
        Some(90),
        Some(11),
    );
    assert_eq!(
        (invalid.unpriced_requests, invalid.incomplete_requests),
        (1, 1)
    );
    assert!(invalid.display().contains("cost unknown (1 unpriced)"));
}

#[test]
fn anthropic_totals_cache_pricing_and_unknown_models() {
    let usage = anthropic_priced_usage(
        "claude-sonnet-4-6",
        Some(1_000_000),
        Some(100_000),
        Some(400_000),
        None,
        None,
        None,
        None,
    );
    assert_eq!(usage.input, 1_400_000);
    assert_eq!(usage.cached, 400_000);
    assert!((usage.known_usd - 4.62).abs() < 1e-9);
    assert_eq!(usage.unpriced_requests, 0);
    let writes = anthropic_priced_usage(
        "claude-sonnet-4-6",
        Some(1_000_000),
        Some(100_000),
        Some(400_000),
        Some(200_000),
        None,
        None,
        None,
    );
    assert_eq!(writes.input, 1_600_000);
    assert_eq!(writes.cache_creation, 200_000);
    assert!((writes.known_usd - 4.62).abs() < 1e-9);
    assert_eq!(writes.unpriced_requests, 1);
    assert!(writes.display().contains("200,000 cache creation"));
    assert!(writes.display().contains("$4.62 est. + unknown cost"));
    let unknown = anthropic_priced_usage(
        "future-model",
        Some(10),
        Some(5),
        Some(20),
        Some(30),
        None,
        None,
        None,
    );
    assert_eq!(unknown.input, 60);
    assert_eq!(unknown.known_usd, 0.0);
    assert!(unknown.display().contains("cost unknown"));
    let partial = anthropic_priced_usage(
        "claude-sonnet-4-6",
        None,
        Some(5),
        None,
        None,
        None,
        None,
        None,
    );
    assert_eq!(partial.incomplete_requests, 1);
    assert_eq!(partial.unpriced_requests, 1);
}

#[test]
fn anthropic_accounts_days_and_storage_are_isolated() {
    let dir = tempfile::tempdir().unwrap();
    let anthropic = dir.path().join("anthropic_oauth_usage.json");
    let openai = dir.path().join("openai_oauth_usage.json");
    let before = Local.with_ymd_and_hms(2026, 10, 22, 23, 59, 59).unwrap();
    let after = Local.with_ymd_and_hms(2026, 10, 23, 0, 0, 0).unwrap();
    let usage = anthropic_priced_usage(
        "claude-sonnet-4-6",
        Some(10),
        Some(5),
        Some(20),
        Some(30),
        None,
        None,
        None,
    );
    update(&anthropic, "one", &usage, before).unwrap();
    update(&anthropic, "one", &usage, after).unwrap();
    update(&anthropic, "two", &usage, after).unwrap();
    let store = load(&anthropic).unwrap();
    assert_eq!(store.accounts["one"].lifetime.input, 120);
    assert_eq!(store.accounts["one"].lifetime.cache_creation, 60);
    assert_eq!(store.accounts["two"].lifetime.input, 60);
    assert!(summary(&store, "one", after)[0].1.starts_with("60 in"));
    assert!(
        summary(&store, "absent", after)[0]
            .1
            .contains("No recorded usage")
    );
    assert!(!openai.exists());
    let old = priced_usage("gpt-5.5", None, Some(10), Some(5), None);
    assert!(
        serde_json::to_value(old)
            .unwrap()
            .get("cache_creation")
            .is_none()
    );
}

#[test]
fn anthropic_cache_ttl_and_fast_tier_pricing() {
    for (tier, expected) in [
        (None, 15.875),
        (Some("auto"), 95.25),
        (Some("priority"), 95.25),
    ] {
        let usage = anthropic_priced_usage(
            "claude-opus-4-6",
            Some(1_000_000),
            Some(100_000),
            Some(500_000),
            Some(1_000_000),
            tier,
            Some(500_000),
            Some(500_000),
        );
        assert!((usage.known_usd - expected).abs() < 1e-9);
        assert_eq!(usage.unpriced_requests, 0);
        assert_eq!(usage.input, 2_500_000);
    }
    for (created, five, hour) in [
        (100, Some(99), Some(0)),
        (100, None, None),
        (100, Some(u64::MAX), Some(101)),
        (0, Some(1), Some(0)),
    ] {
        let usage = anthropic_priced_usage(
            "claude-opus-4-6",
            Some(1_000_000),
            Some(0),
            None,
            Some(created),
            None,
            five,
            hour,
        );
        assert_eq!(usage.unpriced_requests, 1);
        assert_eq!(usage.known_usd, 5.0);
    }
    for (five, hour, expected) in [(Some(1_000_000), None, 6.25), (None, Some(1_000_000), 10.0)] {
        let usage = anthropic_priced_usage(
            "claude-opus-4-6",
            Some(0),
            Some(0),
            None,
            Some(1_000_000),
            None,
            five,
            hour,
        );
        assert_eq!(usage.known_usd, expected);
        assert_eq!(usage.unpriced_requests, 0);
    }
}

#[test]
fn display_compacts_large_usage_counts() {
    let totals = Totals {
        requests: 12_346,
        input: 12_345_678,
        output: 999,
        cached: 1_234_567,
        cache_creation: 0,
        known_usd: 12.3456,
        unpriced_requests: 12_345,
        incomplete_requests: 1,
        ..Totals::default()
    };
    assert_eq!(
        totals.display(),
        "12.346 Mil in · 999 out · 1.235 Mil cached · $12.35 est. + unknown cost (12,345 unpriced) · partial tokens"
    );
    let max = Totals {
        requests: 1,
        input: u64::MAX,
        ..Totals::default()
    };
    assert!(max.display().starts_with("18.447 Quint in · 0 out"));
}

#[test]
fn compact_token_units_keep_small_counts_exact() {
    for (tokens, expected) in [
        (0, "0"),
        (999_999, "999,999"),
        (1_000_000, "1.000 Mil"),
        (2_456_000_000, "2.456 Bil"),
        (1_000_000_000_000, "1.000 Tril"),
    ] {
        assert_eq!(format_usage_tokens(tokens), expected);
    }
}

#[test]
fn compact_display_omits_empty_cache_and_preserves_small_costs() {
    let totals = Totals {
        requests: 1,
        input: 1_234,
        output: 56,
        known_usd: 0.0001,
        ..Totals::default()
    };
    assert_eq!(totals.display(), "1,234 in · 56 out · <$0.01 est.");
    assert_eq!(Totals::default().display(), "No recorded usage");
}

#[test]
fn cached_input_discount_and_output_semantics() {
    let usage = priced_usage(
        "gpt-5.5",
        None,
        Some(1_000_000),
        Some(100_000),
        Some(400_000),
    );
    assert!((usage.known_usd - 10.9).abs() < 1e-9);
    assert_eq!(usage.input, 1_000_000);
    assert_eq!(usage.output, 100_000);
    let priority = priced_usage(
        "gpt-5.5",
        Some("priority"),
        Some(1_000_000),
        Some(0),
        Some(0),
    );
    assert!((priority.known_usd - 12.5).abs() < 1e-9);
}

#[test]
fn astra_equivalent_cost_uses_actual_context_length_and_tier() {
    let at_limit = priced_usage(
        "gpt-6-astra",
        None,
        Some(272_000),
        Some(1_000),
        Some(100_000),
    );
    assert!((at_limit.known_usd - 1.87).abs() < 1e-9);
    assert_eq!(at_limit.unpriced_requests, 0);
    let above = priced_usage(
        "gpt-6-astra[1m]",
        None,
        Some(272_001),
        Some(1_000),
        Some(100_000),
    );
    assert!((above.known_usd - 3.71502).abs() < 1e-9);
    for (tier, multiplier) in [("flex", 0.5), ("priority", 2.0)] {
        let usage = priced_usage(
            "gpt-6-astra",
            Some(tier),
            Some(272_001),
            Some(1_000),
            Some(100_000),
        );
        assert!((usage.known_usd - 3.71502 * multiplier).abs() < 1e-9);
    }
}

#[test]
fn directional_evidence_distinguishes_reported_zero_from_absence() {
    let model = "claude-sonnet-4-6";
    let claude = |input, output, read| {
        anthropic_priced_usage(model, input, output, read, None, None, None, None)
    };
    for (input, output, tokens) in [
        (None, None, "tokens unknown"),
        (None, Some(9), "unknown in · 9 out"),
        (None, Some(0), "unknown in · 0 out"),
        (Some(0), None, "0 in · unknown out"),
        (Some(0), Some(0), "0 in · 0 out"),
    ] {
        let cost = if input.is_some() && output.is_some() {
            "$0.00 est."
        } else {
            "cost unknown (1 unpriced) · partial tokens"
        };
        for usage in [
            priced_usage("gpt-5.5", None, input, output, None),
            claude(input, output, None),
        ] {
            assert_eq!(usage.display(), format!("{tokens} · {cost}"));
        }
    }
    let cached = claude(None, Some(0), Some(5)).display();
    assert!(cached.starts_with("unknown in · 0 out · 5 cached"));
}

#[test]
fn directional_evidence_survives_legacy_merges_and_late_writes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("usage.json");
    std::fs::write(
        &path,
        r#"{"accounts":{"one":{"lifetime":{
                "requests":1,"input":0,"output":9,"unpriced_requests":1,"incomplete_requests":1
            }}}}"#,
    )
    .unwrap();
    let today = Local.with_ymd_and_hms(2026, 9, 6, 12, 0, 0).unwrap();
    let prior = Local.with_ymd_and_hms(2026, 9, 5, 12, 0, 0).unwrap();
    let write = |input, output, when| {
        let usage = priced_usage("gpt-5.5", None, input, output, None);
        update(&path, "one", &usage, when).unwrap();
    };
    write(None, Some(0), today);
    let rows = summary(&load(&path).unwrap(), "one", today);
    assert!(rows[1].1.starts_with("unknown in · 9 out"));
    write(Some(0), None, prior);
    write(None, None, today);
    let rows = summary(&load(&path).unwrap(), "one", today);
    assert_eq!(
        rows[0].1,
        "unknown in · 0 out · cost unknown (2 unpriced) · partial tokens"
    );
    assert_eq!(
        rows[1].1,
        "0 in · 9 out · cost unknown (4 unpriced) · partial tokens · since 2026-09-05"
    );

    let mut legacy: Totals =
        serde_json::from_str(r#"{"requests":1,"incomplete_requests":1}"#).unwrap();
    assert!(legacy.display().starts_with("tokens unknown"));
    legacy.requests = 2; // At least one complete measurement, even with old zero counters.
    assert!(legacy.display().starts_with("0 in · 0 out"));
}

#[test]
fn unknown_and_partial_are_not_zero_cost() {
    let unknown = priced_usage("future-model", None, Some(25), Some(10), None);
    assert_eq!(unknown.unpriced_requests, 1);
    assert!(unknown.display().contains("cost unknown"));
    assert!(!unknown.display().contains("$0"));
    let mut mixed = priced_usage("gpt-5.5", None, Some(10), Some(5), None);
    mixed.add(&unknown);
    assert!(mixed.display().contains("+ unknown cost"));
    for usage in [
        priced_usage("gpt-5.5", None, None, Some(1), None),
        priced_usage("gpt-5.5", None, Some(2), Some(1), Some(3)),
    ] {
        assert_eq!(usage.unpriced_requests, 1);
        assert!(usage.display().contains("partial tokens"));
    }
}

#[test]
fn local_midnight_roundtrip_account_isolation_and_no_spend() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("usage.json");
    let before = Local.with_ymd_and_hms(2026, 9, 5, 23, 59, 59).unwrap();
    let after = Local.with_ymd_and_hms(2026, 9, 6, 0, 0, 0).unwrap();
    let usage = priced_usage("gpt-5.5", None, Some(50), Some(20), Some(10));
    update(&path, "one", &usage, before).unwrap();
    update(&path, "one", &usage, after).unwrap();
    update(&path, "two", &usage, after).unwrap();
    let store = load(&path).unwrap();
    let rows = summary(&store, "one", after);
    assert!(rows[0].1.contains("50 in · 20 out"));
    assert!(rows[1].1.contains("100 in · 40 out"));
    assert!(rows[1].1.contains("since 2026-09-05"));
    assert_eq!(rows[2].0, "Tracking");
    assert!(rows[2].1.contains("not a bill"));
    assert!(rows[2].1.contains("local midnight"));
    assert!(!rows[0].1.contains("not a bill"));
    assert_eq!(store.accounts["two"].lifetime.input, 50);
    assert!(
        summary(&store, "absent", after)[0]
            .1
            .contains("No recorded usage")
    );
    assert!(!std::fs::read_to_string(path).unwrap().contains("spend"));
}

#[test]
fn concurrent_writers_preserve_every_increment() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("usage.json");
    std::thread::scope(|scope| {
        for _ in 0..8 {
            let path = &path;
            scope.spawn(move || {
                for _ in 0..10 {
                    update(
                        path,
                        "one",
                        &priced_usage("gpt-5.5", None, Some(1), Some(2), None),
                        Local::now(),
                    )
                    .unwrap();
                }
            });
        }
    });
    let store = load(&path).unwrap();
    assert_eq!(store.accounts["one"].lifetime.requests, 80);
    assert_eq!(store.accounts["one"].lifetime.output, 160);
}

#[test]
fn process_writer_child() {
    let Some(path) = jcode_env::var_os("JCODE_OAUTH_TEST_LEDGER") else {
        return;
    };
    for _ in 0..10 {
        update(
            Path::new(&path),
            "one",
            &priced_usage("gpt-5.5", None, Some(1), Some(2), None),
            Local::now(),
        )
        .unwrap();
    }
}

#[test]
fn concurrent_processes_preserve_every_increment() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("usage.json");
    let executable = std::env::current_exe().unwrap();
    let mut children = Vec::new();
    for _ in 0..4 {
        children.push(
            jcode_env::command(&executable)
                .args([
                    "--exact",
                    "provider_activity::oauth_usage::tests::process_writer_child",
                ])
                .env("JCODE_OAUTH_TEST_LEDGER", &path)
                .stdout(std::process::Stdio::null())
                .spawn()
                .unwrap(),
        );
    }
    for mut child in children {
        assert!(child.wait().unwrap().success());
    }
    assert_eq!(load(&path).unwrap().accounts["one"].lifetime.requests, 40);
}

#[test]
fn usage_reads_backup_without_repair_and_next_write_preserves_it() {
    let dir = tempfile::tempdir().unwrap();
    let now = Local::now();
    let usage = priced_usage("gpt-5.5", None, Some(50), Some(20), Some(10));
    for name in ["openai_oauth_usage.json", "anthropic_oauth_usage.json"] {
        let path = dir.path().join(name);
        let backup = path.with_extension("bak");
        update(&path, "one", &usage, now).unwrap();
        let good = std::fs::read(&path).unwrap();
        std::fs::rename(&path, &backup).unwrap();
        std::fs::write(&path, "broken").unwrap();

        let rows = summary(&load(&path).unwrap(), "one", now);
        assert!(rows[0].1.starts_with("50 in"));
        assert_eq!(std::fs::read(&path).unwrap(), b"broken");
        assert_eq!(std::fs::read(&backup).unwrap(), good);

        update(&path, "one", &usage, now).unwrap();
        let updated: Store = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(updated.accounts["one"].lifetime.input, 100);
        assert_eq!(std::fs::read(&backup).unwrap(), good);
    }
}

#[test]
fn corrupt_ledger_is_not_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("usage.json");
    std::fs::write(&path, "broken").unwrap();
    assert!(update(&path, "one", &Totals::default(), Local::now()).is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "broken");
}

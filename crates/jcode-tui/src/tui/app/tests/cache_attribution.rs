// Purpose: Verify KV cache miss notices, baselines and attribution for documented invalidations, model, provider, account and session switches.
// Invariants: A documented invalidation or legitimate switch never raises the harness alarm, and a baseline from another session is never compared.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/cache_attribution.rs
// ├── crates/jcode-base/src/cache_invalidation.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/anthropic.rs
// ├── crates/jcode-base/src/storage/test_support.rs
// ├── crates/jcode-tui/src/tui/app/accounting.rs
// ├── crates/jcode-tui/src/tui/app/cache_baseline.rs
// ├── crates/jcode-tui/src/tui/app/cache_request.rs
// ├── crates/jcode-tui/src/tui/app/cache_usage.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_prompt_accounting.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// └── external: std [test]
use super::*;

#[test]
fn documented_invalidation_downgrades_kv_cache_alarm_to_attribution() {
    let _invalidation_guard = crate::storage::lock_test_env();
    // Config/skill reloads legitimately change the system prompt mid-session.
    // Those sites document the invalidation; a harness-attributed miss that
    // follows must be surfaced as an informational "refresh" with the cause,
    // not as the unexplained harness-bust alarm.
    let mut app = create_test_app();
    crate::provider::anthropic::set_cache_ttl_1h(true);
    crate::cache_invalidation::clear_for_tests();

    let messages = vec![
        Message::user("first prompt"),
        Message::assistant_text("first answer"),
        Message::user("second prompt"),
    ];
    let baseline_signature = App::kv_cache_request_signature(&messages, &[], "system PROMPT A", "");
    let session_id = app.kv_cache_session_id();
    let provider = app.kv_cache_provider_name();
    let model = app.kv_cache_provider_model();
    app.kv_cache.kv_cache_baseline = Some(KvCacheBaseline {
        cache_ttl_secs: Some(3600),
        session_id,
        cache_generation: app.kv_cache.cache_generation,
        input_tokens: 50_000,
        completed_at: Instant::now(),
        utc_day: 0,
        provider,
        model,
        upstream_provider: None,
        account: None,
        signature: Some(baseline_signature),
    });

    // The documented cause lands between the baseline and the busted request.
    crate::cache_invalidation::record("config reload", "modified_changed=true");

    app.begin_kv_cache_request(&messages, &[], "system PROMPT B", "");
    app.streaming.streaming_input_tokens = 50_000;
    app.streaming.streaming_cache_read_tokens = Some(0);
    app.streaming.streaming_cache_creation_tokens = Some(50_000);
    app.kv_cache.current_api_usage_recorded = false;
    record_reported_test_cache_usage(&mut app);

    let notice = app
        .display_messages()
        .iter()
        .find(|message| message.role == "system" && message.content.contains("KV cache refresh"))
        .expect("documented invalidation should push an attribution notice");
    assert!(notice.content.contains("config reload"), "{notice:?}");
    assert!(
        !app.display_messages()
            .iter()
            .any(|message| message.role == "system" && message.content.contains("KV cache miss")),
        "documented invalidation must not also raise the harness alarm"
    );

    crate::cache_invalidation::clear_for_tests();
}

#[test]
fn kv_cache_baseline_stores_reusable_prompt_tokens() {
    // For split-accounting providers (Anthropic), the reported `input` is only
    // the uncached remainder of the request. The baseline drives the cold-cache
    // warning and miss comparison, so only the read/written boundary is reusable.
    let mut app = create_test_app();
    crate::provider::anthropic::set_cache_ttl_1h(true);

    let messages = vec![Message::user("first prompt")];
    app.begin_kv_cache_request(&messages, &[], "system", "");
    app.streaming.streaming_input_tokens = 700;
    app.streaming.streaming_cache_read_tokens = Some(90_000);
    app.streaming.streaming_cache_creation_tokens = Some(5_000);
    app.kv_cache.current_api_usage_recorded = false;
    record_reported_test_cache_usage(&mut app);

    let baseline = app
        .kv_cache
        .kv_cache_baseline
        .as_ref()
        .expect("completed stream should record a baseline");
    assert_eq!(
        baseline.input_tokens, 95_000,
        "baseline must capture read + creation, excluding the uncached tail"
    );
}

#[test]
fn legitimate_model_switch_miss_pushes_informational_notice() {
    // Switching models legitimately invalidates the cache; that is user-driven,
    // not a harness bug, so it must NOT raise the alarm.
    let mut app = create_test_app();
    crate::provider::anthropic::set_cache_ttl_1h(true);

    let messages = vec![
        Message::user("first prompt"),
        Message::assistant_text("first answer"),
        Message::user("second prompt"),
    ];
    let baseline_signature = App::kv_cache_request_signature(&messages, &[], "system", "");
    let session_id = app.kv_cache_session_id();
    app.kv_cache.kv_cache_baseline = Some(KvCacheBaseline {
        cache_ttl_secs: Some(3600),
        session_id,
        cache_generation: app.kv_cache.cache_generation,
        input_tokens: 50_000,
        completed_at: Instant::now(),
        utc_day: 0,
        // Same provider, different model than the current request -> ModelSwitch.
        provider: app.kv_cache_provider_name(),
        model: "claude-opus-4-5".to_string(),
        upstream_provider: None,
        account: None,
        signature: Some(baseline_signature),
    });

    app.begin_kv_cache_request(&messages, &[], "system", "");
    app.streaming.streaming_input_tokens = 50_000;
    app.streaming.streaming_cache_read_tokens = Some(0);
    app.streaming.streaming_cache_creation_tokens = Some(50_000);
    app.kv_cache.current_api_usage_recorded = false;
    record_reported_test_cache_usage(&mut app);

    let notice = app
        .display_messages()
        .iter()
        .find(|message| {
            message.role == "system" && message.content.contains("KV cache miss [model switch]")
        })
        .expect("model-switch miss should be visible without harness blame");
    assert!(notice.content.starts_with("ℹ️"), "{notice:?}");
    assert!(notice.content.contains("call 1"), "{notice:?}");
}

#[test]
fn kv_cache_notice_explicit_loss_matrix() {
    for (read, route, expected_reason) in [
        (Some(0), "same", Some("zero read")),
        (Some(20_000), "same", Some("low read")),
        (Some(90_000), "same", Some("low read")),
        (Some(99_500), "same", None),  // provider block rounding
        (Some(100_000), "same", None), // healthy prefix, new tail is not a miss
        (None, "same", None),
        (Some(0), "provider", Some("provider switch")),
        (Some(0), "upstream", Some("upstream switch")),
        (Some(0), "account", Some("account switch")),
        (Some(0), "expired", Some("expired")),
    ] {
        let mut app = create_test_app();
        let mut baseline = KvCacheBaseline {
            cache_ttl_secs: Some(3600),
            session_id: app.kv_cache_session_id(),
            cache_generation: app.kv_cache.cache_generation,
            input_tokens: 100_000,
            completed_at: Instant::now(),
            utc_day: 0,
            provider: app.kv_cache_provider_name(),
            model: app.kv_cache_provider_model(),
            upstream_provider: Some("old upstream".into()),
            account: None,
            signature: None,
        };
        if route == "provider" {
            baseline.provider = "other provider".into();
        }
        if route == "account" {
            baseline.account = Some("fox".into());
        }
        if route == "expired" {
            baseline.provider = "anthropic".into();
            baseline.cache_ttl_secs = Some(1);
            baseline.completed_at = Instant::now() - Duration::from_secs(2);
        }
        let mut request = app.fallback_pending_kv_cache_request();
        request.call_index = 3;
        if route == "account" {
            request.account = Some("otter".into());
        }
        if route == "expired" {
            request.provider = "anthropic".into();
            request.started_at = Some(Instant::now());
        }
        request.upstream_provider = Some(
            if route == "upstream" {
                "new upstream"
            } else {
                "old upstream"
            }
            .into(),
        );
        request.baseline = Some(baseline);
        app.kv_cache.pending_kv_cache_request = Some(request);
        app.streaming.streaming_input_tokens = 110_000; // includes a normal new tail
        app.streaming.streaming_cache_read_tokens = read;
        assert!(record_reported_test_cache_usage(&mut app));
        assert!(
            !record_reported_test_cache_usage(&mut app),
            "same call must deduplicate"
        );
        let notices: Vec<_> = app
            .display_messages()
            .iter()
            .filter(|message| message.content.contains("KV cache miss"))
            .collect();
        if let Some(reason) = expected_reason {
            assert_eq!(notices.len(), 1, "route={route} read={read:?}");
            assert!(notices[0].content.contains(reason), "{:?}", notices[0]);
            assert!(notices[0].content.contains("call 3"));
            assert!(
                notices[0].content.contains("cached / 100K expected"),
                "{:?}",
                notices[0]
            );
            if route == "account" {
                assert!(
                    notices[0].content.contains("account switched fox -> otter"),
                    "{:?}",
                    notices[0]
                );
            }
            assert!(notices[0].content.starts_with("ℹ️"));
        } else {
            assert!(
                notices.is_empty(),
                "route={route} read={read:?}: {notices:?}"
            );
        }
    }
}

#[test]
fn kv_cache_first_fill_without_baseline_is_not_a_miss() {
    for read in [None, Some(0), Some(5_000)] {
        let mut app = create_test_app();
        app.streaming.streaming_input_tokens = 10_000;
        app.streaming.streaming_cache_read_tokens = read;
        assert!(record_reported_test_cache_usage(&mut app));
        assert!(!record_reported_test_cache_usage(&mut app));
        let count = app
            .display_messages()
            .iter()
            .filter(|message| {
                message.content.contains("KV cache miss")
                    || message.content.contains("KV cache cold")
            })
            .count();
        assert_eq!(count, 0);
    }
}

#[test]
fn kv_cache_baseline_from_other_session_is_ignored() {
    // A single App can stream multiple sessions over its lifetime. A baseline
    // captured for a large session must not be diffed against a fresh, smaller
    // session, or the new history looks like a broken prefix and emits a
    // spurious `harness:_prefix_changed` miss. See the false positives in
    // ~/.jcode/logs KV_CACHE_USAGE telemetry (common_prefix=0, current
    // message_count << baseline_message_count, yet read_pct=100/miss=none).
    let mut app = create_test_app();
    app.is_remote = true;
    app.remote_session_id = Some("session_big".to_string());

    let big_history: Vec<Message> = (0..40)
        .map(|i| Message::user(format!("big session message {i}").as_str()))
        .collect();
    let big_signature = App::kv_cache_request_signature(&big_history, &[], "system", "");
    app.kv_cache.kv_cache_baseline = Some(KvCacheBaseline {
        cache_ttl_secs: Some(3600),
        session_id: Some("session_big".to_string()),
        cache_generation: app.kv_cache.cache_generation,
        input_tokens: 200_000,
        completed_at: Instant::now(),
        utc_day: 0,
        provider: "anthropic".to_string(),
        model: "claude-opus-4-6".to_string(),
        upstream_provider: None,
        account: None,
        signature: Some(big_signature),
    });

    // Switch to a brand-new, much smaller session and start its first request.
    app.remote_session_id = Some("session_small".to_string());
    let small_signature = App::kv_cache_request_signature(
        &[Message::user("hello from small session")],
        &[],
        "system",
        "",
    );
    app.begin_remote_kv_cache_request(small_signature);

    let request = app
        .kv_cache
        .pending_kv_cache_request
        .as_ref()
        .expect("request should be pending");
    assert!(
        request.baseline.is_none(),
        "foreign-session baseline must be treated as absent: {:?}",
        request.baseline
    );
    assert_eq!(
        request.baseline_messages_prefix_matches, None,
        "no cross-session prefix comparison should happen"
    );
}

#[test]
fn kv_cache_baseline_same_session_still_compares() {
    let mut app = create_test_app();
    app.is_remote = true;
    app.remote_session_id = Some("session_same".to_string());

    let history = vec![
        Message::user("first prompt"),
        Message::assistant_text("first answer"),
    ];
    let baseline_signature = App::kv_cache_request_signature(&history, &[], "system", "");
    app.kv_cache.kv_cache_baseline = Some(KvCacheBaseline {
        cache_ttl_secs: Some(3600),
        session_id: Some("session_same".to_string()),
        cache_generation: app.kv_cache.cache_generation,
        input_tokens: 1_000,
        completed_at: Instant::now(),
        utc_day: 0,
        provider: "anthropic".to_string(),
        model: "claude-opus-4-6".to_string(),
        upstream_provider: None,
        account: None,
        signature: Some(baseline_signature),
    });

    // Append-only growth in the same session keeps the prefix intact.
    let mut grown = history.clone();
    grown.push(Message::user("follow up"));
    let grown_signature = App::kv_cache_request_signature(&grown, &[], "system", "");
    app.begin_remote_kv_cache_request(grown_signature);

    let request = app
        .kv_cache
        .pending_kv_cache_request
        .as_ref()
        .expect("request should be pending");
    assert!(
        request.baseline.is_some(),
        "same-session baseline should be retained"
    );
    assert_eq!(
        request.baseline_messages_prefix_matches,
        Some(true),
        "append-only same-session growth keeps the cached prefix"
    );
}

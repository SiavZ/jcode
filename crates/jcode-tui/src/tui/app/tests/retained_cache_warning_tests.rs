// Purpose: Exercise cache signatures, idle expiry, warning persistence and harness-induced misses.
// Invariants: Unsent metadata cannot break the prefix and a new write rearms the idle warning.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/retained_cache_warning_tests.rs
// ├── crates/jcode-base/src/cache_invalidation.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/cache_request.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_prompt_accounting.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app_helpers_01.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── external: chrono [test]
// └── external: std [test]
#[test]
fn kv_cache_signature_ignores_non_transmitted_message_metadata() {
    use crate::message::{ContentBlock, Message, Role};

    // A boundary assistant message that has already been sent upstream. The
    // provider only ever receives its `Text` block; the struct-level timestamp
    // and tool_duration_ms, plus any history-only ReasoningTrace block, are
    // never part of the prompt token stream.
    let baseline_messages = vec![
        Message::user("first prompt"),
        Message {
            role: Role::Assistant,
            content: vec![ContentBlock::Text {
                text: "boundary answer".to_string(),
                cache_control: None,
            }]
            .into(),
            timestamp: Some(chrono::Utc::now()),
            tool_duration_ms: None,
        },
    ];

    // Next request: the same boundary message but with volatile/harness-only
    // fields backfilled in memory, then two appended messages. This mirrors the
    // real production sequence where PROVIDER_CANONICAL_INPUT stayed append-only
    // yet the harness previously reported harness:_prefix_changed.
    let mut current_messages = vec![
        Message::user("first prompt"),
        Message {
            role: Role::Assistant,
            content: vec![
                ContentBlock::Text {
                    text: "boundary answer".to_string(),
                    // Ephemeral cache breakpoint that hops to the newest message.
                    cache_control: Some(crate::message::CacheControl::ephemeral(None)),
                },
                // History-only reasoning trace, never replayed to a provider.
                ContentBlock::ReasoningTrace {
                    text: "internal scratch thinking".to_string(),
                },
            ]
            .into(),
            // Backfilled after the tool ran / a newer turn was committed.
            timestamp: Some(chrono::Utc::now() + chrono::Duration::seconds(5)),
            tool_duration_ms: Some(1234),
        },
    ];
    current_messages.push(Message::user("follow up"));
    current_messages.push(Message::assistant_text("second answer"));

    let baseline = App::kv_cache_request_signature(&baseline_messages, &[], "system", "");
    let current = App::kv_cache_request_signature(&current_messages, &[], "system", "");

    assert!(
        App::kv_cache_signatures_prefix_match(&current, &baseline),
        "non-transmitted metadata changes on the boundary message must not break the cache prefix"
    );
    assert_eq!(
        App::kv_cache_common_prefix_messages(&current, &baseline),
        baseline_messages.len(),
        "the whole prior request should still count as a common prefix"
    );
}

#[test]
fn cold_cache_warning_is_persisted_when_starting_next_request() {
    let mut app = create_test_app();
    app.is_remote = true;
    app.runtime_mode = AppRuntimeMode::RemoteClient;
    app.remote_provider_name = Some("anthropic".to_string());
    app.remote_provider_model = Some("claude-opus-4-6".to_string());
    crate::provider::anthropic::set_cache_ttl_1h(true);
    app.display_messages.push(DisplayMessage::user("first"));
    let session_id = app.kv_cache_session_id();
    app.kv_cache.kv_cache_baseline = Some(KvCacheBaseline {
        cache_ttl_secs: Some(3600),
        session_id,
        cache_generation: app.kv_cache.cache_generation,
        input_tokens: 911_873,
        completed_at: Instant::now() - Duration::from_secs(3723),
        utc_day: 0,
        provider: "anthropic".to_string(),
        model: "claude-opus-4-6".to_string(),
        upstream_provider: None,
        account: None,
        signature: None,
    });

    app.display_messages.push(DisplayMessage::user("second"));
    app.begin_kv_cache_request(&[Message::user("second")], &[], "system", "");

    let warning = app
        .display_messages()
        .iter()
        .find(|message| {
            message.role == "system" && message.content.contains("Prompt cache went cold")
        })
        .expect("cold cache warning should be persisted in the transcript");
    assert!(warning.content.contains("911K"));
    assert!(warning.content.contains("went cold 2m ago"), "{warning:?}");
    assert!(
        warning.content.lines().count() == 1,
        "cold-cache warning must stay one line: {warning:?}"
    );
}

#[test]
fn cold_cache_warning_fires_on_idle_tick_before_next_message() {
    // The whole point of the warning is to appear *before* the user submits
    // the next message, so they can decide to /cache-extend or compact. The
    // idle tick must therefore push it as soon as the TTL expires, not wait
    // for the next request to start.
    let mut app = create_test_app();
    app.is_remote = true;
    app.runtime_mode = AppRuntimeMode::RemoteClient;
    app.remote_provider_name = Some("anthropic".to_string());
    app.remote_provider_model = Some("claude-opus-4-6".to_string());
    crate::provider::anthropic::set_cache_ttl_1h(true);
    app.display_messages.push(DisplayMessage::user("first"));
    let session_id = app.kv_cache_session_id();
    app.kv_cache.kv_cache_baseline = Some(KvCacheBaseline {
        cache_ttl_secs: Some(3600),
        session_id,
        cache_generation: app.kv_cache.cache_generation,
        input_tokens: 42_000,
        completed_at: Instant::now() - Duration::from_secs(3700),
        utc_day: 0,
        provider: "anthropic".to_string(),
        model: "claude-opus-4-6".to_string(),
        upstream_provider: None,
        account: None,
        signature: None,
    });

    assert!(
        app.maybe_push_idle_cold_cache_warning(),
        "idle tick should push the cold-cache warning once the TTL expires"
    );
    let warning = app
        .display_messages()
        .iter()
        .find(|message| {
            message.role == "system" && message.content.contains("Prompt cache went cold")
        })
        .expect("idle cold cache warning should be persisted in the transcript");
    assert!(
        warning.content.contains("next turn may resend"),
        "{warning:?}"
    );
    assert!(
        !warning.content.contains("ago"),
        "idle warning should not report a stale 'went cold N ago' detail: {warning:?}"
    );

    // Subsequent ticks for the same cold period must not spam the transcript.
    assert!(!app.maybe_push_idle_cold_cache_warning());
    let count = app
        .display_messages()
        .iter()
        .filter(|message| message.content.contains("Prompt cache went cold"))
        .count();
    assert_eq!(count, 1);

    // And the request-start fallback must not duplicate the idle warning.
    app.display_messages.push(DisplayMessage::user("second"));
    app.begin_kv_cache_request(&[Message::user("second")], &[], "system", "");
    let count = app
        .display_messages()
        .iter()
        .filter(|message| message.content.contains("Prompt cache went cold"))
        .count();
    assert_eq!(
        count, 1,
        "request start should not repeat the warning for the same cold period"
    );
}

#[test]
fn idle_cold_cache_warning_waits_for_ttl_and_rearms_after_new_cache_write() {
    let mut app = create_test_app();
    app.is_remote = true;
    app.runtime_mode = AppRuntimeMode::RemoteClient;
    app.remote_provider_name = Some("anthropic".to_string());
    app.remote_provider_model = Some("claude-opus-4-6".to_string());
    crate::provider::anthropic::set_cache_ttl_1h(true);
    app.display_messages.push(DisplayMessage::user("first"));
    let session_id = app.kv_cache_session_id();
    app.kv_cache.kv_cache_baseline = Some(KvCacheBaseline {
        cache_ttl_secs: Some(3600),
        session_id: session_id.clone(),
        cache_generation: app.kv_cache.cache_generation,
        input_tokens: 42_000,
        completed_at: Instant::now() - Duration::from_secs(60),
        utc_day: 0,
        provider: "anthropic".to_string(),
        model: "claude-opus-4-6".to_string(),
        upstream_provider: None,
        account: None,
        signature: None,
    });

    assert!(
        !app.maybe_push_idle_cold_cache_warning(),
        "a warm cache must not warn"
    );

    // TTL expires: warn once.
    app.kv_cache
        .kv_cache_baseline
        .as_mut()
        .unwrap()
        .completed_at = Instant::now() - Duration::from_secs(3700);
    assert!(app.maybe_push_idle_cold_cache_warning());
    assert!(!app.maybe_push_idle_cold_cache_warning());

    // A new completed call refreshes the baseline (new cache write), which
    // re-arms the warning for the next cold period.
    app.kv_cache
        .kv_cache_baseline
        .as_mut()
        .unwrap()
        .completed_at = Instant::now() - Duration::from_secs(3800);
    assert!(
        app.maybe_push_idle_cold_cache_warning(),
        "a fresh cache write should re-arm the cold warning"
    );
}

#[test]
fn harness_caused_kv_cache_miss_pushes_in_chat_alarm() {
    let _invalidation_guard = crate::storage::lock_test_env();
    // A warm session whose system prompt hash silently changes between turns is
    // the exact failure mode of the skill-ordering bug: the conversation only
    // grew, yet the cached prefix is invalidated. We must surface that loudly.
    let mut app = create_test_app();
    crate::provider::anthropic::set_cache_ttl_1h(true);

    let messages = vec![
        Message::user("first prompt"),
        Message::assistant_text("first answer"),
        Message::user("second prompt"),
    ];

    // Baseline captured last turn with a *different* system static hash.
    let baseline_signature = App::kv_cache_request_signature(&messages, &[], "system PROMPT A", "");
    let session_id = app.kv_cache_session_id();
    // Match the live provider/model exactly so the miss is classified as a
    // harness system change rather than a provider/model switch.
    let provider = app.kv_cache_provider_name();
    let model = app.kv_cache_provider_model();
    app.kv_cache.kv_cache_baseline = Some(KvCacheBaseline {
        cache_ttl_secs: Some(3600),
        session_id,
        cache_generation: app.kv_cache.cache_generation,
        input_tokens: 50_000,
        // Later than any entry a parallel test puts in the process-wide
        // invalidation journal: a documented invalidation would downgrade the
        // alarm to the informational attribution notice.
        completed_at: Instant::now() + std::time::Duration::from_secs(3600),
        utc_day: 0,
        provider,
        model,
        upstream_provider: None,
        account: None,
        signature: Some(baseline_signature),
    });

    // This turn: same provider/model, conversation grew, but the system prompt
    // changed (hash differs). Register the pending request, then complete the
    // stream with a near-zero cache read to model the bust.
    app.begin_kv_cache_request(&messages, &[], "system PROMPT B", "");
    app.streaming.streaming_input_tokens = 50_000;
    app.streaming.streaming_cache_read_tokens = Some(0);
    app.streaming.streaming_cache_creation_tokens = Some(50_000);
    app.kv_cache.current_api_usage_recorded = false;
    record_reported_test_cache_usage(&mut app);

    let alarm = app
        .display_messages()
        .iter()
        .find(|message| message.role == "system" && message.content.contains("KV cache miss"))
        .expect("harness-caused cache miss should push an in-chat alarm");
    assert!(
        alarm.content.contains("harness: system changed"),
        "{alarm:?}"
    );
    assert!(alarm.content.contains("50K"), "{alarm:?}");
}

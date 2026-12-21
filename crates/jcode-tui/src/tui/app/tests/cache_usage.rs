// Purpose: Verify that compaction resets the KV cache baseline and that remote token usage and history totals feed the cache stats report.
// Invariants: A request in flight before compaction cannot restore the old baseline, and repeated remote usage snapshots are counted once.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/cache_usage.rs
// ├── crates/jcode-base/src/compaction.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/accounting.rs
// ├── crates/jcode-tui/src/tui/app/cache_baseline.rs
// ├── crates/jcode-tui/src/tui/app/cache_request.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_info.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_prompt_accounting.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/backend/connection_state.rs
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

#[test]
fn compaction_invalidates_kv_cache_baseline_and_stale_completion_cannot_restore_it() {
    let mut app = create_test_app();
    app.is_remote = true;
    app.remote_session_id = Some("session_compacted".to_string());

    let old_history: Vec<Message> = (0..176)
        .map(|i| Message::user(format!("old message {i}").as_str()))
        .collect();
    let old_signature = App::kv_cache_request_signature(&old_history, &[], "system", "memory");
    app.kv_cache.kv_cache_baseline = Some(KvCacheBaseline {
        cache_ttl_secs: Some(3600),
        session_id: Some("session_compacted".to_string()),
        cache_generation: app.kv_cache.cache_generation,
        input_tokens: 80_169,
        completed_at: Instant::now(),
        utc_day: 0,
        provider: app.kv_cache_provider_name(),
        model: app.kv_cache_provider_model(),
        upstream_provider: None,
        account: None,
        signature: Some(old_signature.clone()),
    });

    // Model the request that was already in flight when background compaction
    // finished. Its completion must not re-establish a pre-compaction baseline.
    app.begin_remote_kv_cache_request(old_signature);
    let old_generation = app.kv_cache.cache_generation;
    app.handle_compaction_event(crate::compaction::CompactionEvent {
        trigger: "semantic".to_string(),
        pre_tokens: Some(80_169),
        post_tokens: Some(27_641),
        tokens_saved: Some(52_528),
        duration_ms: Some(500),
        messages_dropped: None,
        messages_compacted: Some(173),
        summary_chars: Some(10_000),
        active_messages: Some(3),
    });
    assert_ne!(app.kv_cache.cache_generation, old_generation);
    assert!(app.kv_cache.kv_cache_baseline.is_none());

    app.streaming.streaming_input_tokens = 80_169;
    app.streaming.streaming_cache_read_tokens = Some(80_000);
    app.streaming.streaming_cache_creation_tokens = Some(0);
    app.kv_cache.current_api_usage_recorded = false;
    record_reported_test_cache_usage(&mut app);
    assert!(
        app.kv_cache_baseline_for_current_session().is_none(),
        "a pre-compaction request completion must remain stale"
    );

    // The first compacted request is a new cache generation, not an unexplained
    // mutation of the old 176-message prefix.
    let compacted = vec![
        Message::user("compaction summary"),
        Message::assistant_text("recent answer"),
        Message::user("next tool callback"),
    ];
    let compacted_signature = App::kv_cache_request_signature(&compacted, &[], "system", "");
    app.begin_remote_kv_cache_request(compacted_signature);
    let request = app
        .kv_cache
        .pending_kv_cache_request
        .as_ref()
        .expect("compacted request should be pending");
    assert!(request.baseline.is_none());
    assert_eq!(request.baseline_messages_prefix_matches, None);

    app.streaming.streaming_input_tokens = 27_641;
    app.streaming.streaming_cache_read_tokens = Some(20_224);
    app.streaming.streaming_cache_creation_tokens = Some(0);
    app.kv_cache.current_api_usage_recorded = false;
    record_reported_test_cache_usage(&mut app);

    assert!(app.kv_cache.kv_cache_miss_samples.is_empty());
    assert!(
        !app.display_messages()
            .iter()
            .any(|message| message.content.contains("KV cache miss")),
        "compaction must not surface as a harness-caused cache miss"
    );
}

#[test]
fn native_compaction_application_invalidates_kv_cache_baseline_before_continuation() {
    let mut app = create_test_app();
    let old_history: Vec<Message> = (0..264)
        .map(|i| Message::user(format!("old message {i}").as_str()))
        .collect();
    let old_signature = App::kv_cache_request_signature(&old_history, &[], "system", "");
    app.kv_cache.kv_cache_baseline = Some(KvCacheBaseline {
        cache_ttl_secs: Some(3600),
        session_id: app.kv_cache_session_id(),
        cache_generation: app.kv_cache.cache_generation,
        input_tokens: 262_419,
        completed_at: Instant::now(),
        utc_day: 0,
        provider: app.kv_cache_provider_name(),
        model: app.kv_cache_provider_model(),
        upstream_provider: None,
        account: None,
        signature: Some(old_signature),
    });
    let old_generation = app.kv_cache.cache_generation;

    app.apply_openai_native_compaction("enc_native_test".to_string(), old_history.len())
        .expect("native compaction should persist");

    assert_ne!(app.kv_cache.cache_generation, old_generation);
    assert!(app.kv_cache.kv_cache_baseline.is_none());

    let compacted = vec![
        Message::user("native summary"),
        Message::assistant_text("recent answer"),
        Message::user("next callback"),
    ];
    app.begin_kv_cache_request(&compacted, &[], "system", "");
    let request = app
        .kv_cache
        .pending_kv_cache_request
        .as_ref()
        .expect("compacted request should be pending");
    assert!(request.baseline.is_none());
    assert_eq!(request.baseline_messages_prefix_matches, None);
}

#[test]
fn remote_token_usage_records_cache_stats_before_done_and_dedupes_snapshots() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    app.is_remote = true;
    app.remote_provider_name = Some("OpenAI".to_string());
    app.remote_provider_model = Some("gpt-5.5".to_string());
    app.display_messages
        .push(DisplayMessage::user("live prompt"));

    app.handle_server_event(
        crate::protocol::ServerEvent::KvCacheRequest {
            system_static_hash: 1,
            tools_hash: 2,
            messages_hash: 3,
            message_hashes: vec![11, 22],
            message_count: 2,
            tool_count: 33,
            system_static_chars: 11155,
            tools_json_chars: 35228,
            messages_json_chars: 198612,
            ephemeral_hash: None,
            ephemeral_chars: 2,
            ephemeral_message_count: 0,
        },
        &mut remote,
    );
    app.handle_server_event(
        crate::protocol::ServerEvent::TokenUsage {
            response_only: false,
            prompt_tokens: None,
            pricing: None,
            cache_write_ttls: None,
            effective_budget: None,
            input: 63_762,
            output: 153,
            cache_read_input: Some(0),
            cache_creation_input: None,
        },
        &mut remote,
    );

    assert_eq!(
        app.token_accounting.total_cache_reported_input_tokens,
        63_762
    );
    assert_eq!(app.token_accounting.total_cache_read_tokens, 0);
    assert_eq!(
        app.token_accounting.last_cache_reported_input_tokens,
        Some(63_762)
    );
    assert_eq!(app.token_accounting.total_input_tokens, 63_762);
    assert!(app.last_api_completed.is_some());
    assert!(app.kv_cache.pending_kv_cache_request.is_none());

    app.handle_server_event(
        crate::protocol::ServerEvent::TokenUsage {
            response_only: false,
            prompt_tokens: None,
            pricing: None,
            cache_write_ttls: None,
            effective_budget: None,
            input: 63_762,
            output: 153,
            cache_read_input: Some(0),
            cache_creation_input: None,
        },
        &mut remote,
    );

    assert_eq!(
        app.token_accounting.total_cache_reported_input_tokens,
        63_762
    );
    assert_eq!(app.token_accounting.total_input_tokens, 63_762);

    assert!(super::super::state_ui::handle_info_command(
        &mut app,
        "/cache stats"
    ));
    let stats = app.display_messages().last().unwrap().content.clone();
    assert!(
        stats.contains("- total_cache_reported_input_tokens: 63.8k (63,762)"),
        "{stats}"
    );
    assert!(
        stats.contains("- baseline.signature.messages_json_chars: 198.6k (198,612)"),
        "{stats}"
    );
    assert!(
        stats.contains("- current_api_usage_recorded: true"),
        "{stats}"
    );
}

#[test]
fn cache_stats_uses_remote_history_token_usage_totals() {
    let mut app = create_test_app();
    app.is_remote = true;
    app.remote_total_tokens = Some((1_250_000, 200_000));
    app.remote_token_usage_totals = Some(crate::protocol::TokenUsageTotals {
        cache_prompt_tokens: Some(1_000_000),
        messages_with_token_usage: 3,
        metered_cost_nanos: None,
        partial: false,
        input_tokens: 1_250_000,
        output_tokens: 200_000,
        cache_reported_input_tokens: 1_000_000,
        cache_read_input_tokens: 600_000,
        cache_creation_input_tokens: 50_000,
    });

    assert!(super::super::state_ui::handle_info_command(
        &mut app,
        "/cache stats"
    ));
    let stats = app.display_messages().last().unwrap().content.clone();
    assert!(
        stats.contains("- total_tokens_source: remote_history"),
        "{stats}"
    );
    assert!(
        stats.contains("- total_input_tokens: 1.25m (1,250,000)"),
        "{stats}"
    );
    assert!(
        stats.contains("- cache_totals_source: remote_history"),
        "{stats}"
    );
    assert!(
        stats.contains("- total_cache_reported_input_tokens: 1m (1,000,000)"),
        "{stats}"
    );
    assert!(
        stats.contains("- persisted_token_usage_source: remote_history"),
        "{stats}"
    );
    assert!(stats.contains("- messages_with_token_usage: 3"), "{stats}");
}

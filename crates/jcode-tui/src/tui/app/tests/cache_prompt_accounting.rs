// Purpose: Track usage through tool calls, history replacement, cancellation and Claude cache boundaries.
// Invariants: Count each call once and retain the last reported boundary when no new usage arrives.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/cache_prompt_accounting.rs
// ├── crates/jcode-compaction-core/src/lib.rs
// ├── crates/jcode-message-types/src/conversation.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-provider-core/src/credentials.rs
// ├── crates/jcode-provider-core/src/simple_completion.rs
// ├── crates/jcode-storage/src/lib.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/accounting.rs
// ├── crates/jcode-tui/src/tui/app/cache_baseline.rs
// ├── crates/jcode-tui/src/tui/app/cache_request.rs
// ├── crates/jcode-tui/src/tui/app/cache_usage.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/input/streaming.rs
// ├── crates/jcode-tui/src/tui/app/input_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/local.rs
// ├── crates/jcode-tui/src/tui/app/model_context_budget.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_info.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime_turn_stats.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_prompt_accounting/cache_reports.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_prompt_accounting/cache_yield.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_prompt_accounting/provider_usage.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_recovery.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_02.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/backend/connection_state.rs
// ├── external: tempfile [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/tests/cache_prompt_accounting.rs
// ├── crates/jcode-tui/src/tui/app/tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_attribution.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_prompt_accounting/cache_reports.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_prompt_accounting/cache_yield.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_prompt_accounting/provider_usage.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_retention_routes.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_usage.rs
// ├── crates/jcode-tui/src/tui/app/tests/live_api_cost.rs
// ├── crates/jcode-tui/src/tui/app/tests/live_api_cost/call_settlement.rs
// ├── crates/jcode-tui/src/tui/app/tests/live_api_cost/receipt_history.rs
// ├── crates/jcode-tui/src/tui/app/tests/retained_cache_warning_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/usage_snapshot_corrections.rs
// └── crates/jcode-tui/src/tui/app/tests/usage_snapshot_corrections/attempt_retries.rs
// These fixtures set counters directly for readability, then feed them through
// the same report API that marks a provider request's usage as fresh.
fn record_reported_test_cache_usage(app: &mut App) -> bool {
    app.apply_stream_usage_input_report(
        Some(app.streaming.streaming_input_tokens),
        app.streaming.streaming_cache_read_tokens,
        app.streaming.streaming_cache_creation_tokens,
    );
    app.record_completed_stream_cache_usage()
}

#[test]
fn cache_accounting_new_sparse_report_forgets_only_the_previous_request() {
    let mut app = create_named_provider_test_app("anthropic", "alias");
    for (input, read) in [(Some(100), 10), (None, 20)] {
        app.begin_kv_cache_request(&[Message::user("test")], &[], "system", "");
        assert!(!app.apply_stream_usage_input_report(None, None, None));
        let mut usage = jcode_provider_core::SimpleCompletionUsage::default();
        usage.observe(input, Some(1), Some(read), None);
        app.preview_local_usage(&usage);
        assert!(app.apply_stream_usage_input_report(input, Some(read), None));
        assert_eq!(
            app.streaming.streaming_input_tokens,
            input.unwrap_or_default()
        );
        app.settle_local_call(&usage, true);
    }
    assert_eq!(app.observed_session_tokens(), (130, 2));
    assert!(app.cost.tokens_partial());
    assert_eq!(app.total_session_tokens(), None);
}

#[test]
fn cache_accounting_inline_transport_bit_also_applies_before_settlement() {
    let mut app = create_named_provider_test_app("worker", "alias");
    for (inclusive, prompt, reusable) in [(true, 100, 100), (false, 185, 85)] {
        app.begin_kv_cache_request(&[Message::user("test")], &[], "system", "");
        let mut usage = jcode_provider_core::SimpleCompletionUsage {
            input_includes_cache: Some(inclusive),
            ..Default::default()
        };
        usage.observe(Some(100), Some(7), Some(80), Some(5));
        app.preview_local_usage(&usage);
        app.apply_stream_usage_input_report(Some(100), Some(80), Some(5));
        assert_eq!(app.current_stream_context_tokens(), Some(prompt));
        app.settle_local_call(&usage, true);
        assert_eq!(
            app.token_accounting.cache_next_optimal_input_tokens,
            Some(reusable)
        );
    }
    assert_eq!(app.observed_session_tokens(), (285, 14));
}

#[test]
fn local_usage_counts_tool_continuations_and_queued_prompts_once() {
    let home = tempfile::tempdir().unwrap();
    let _pin = crate::storage::pin_jcode_dir_to(home.path().to_owned());
    seed_gemini_pricing(home.path());
    let mut app =
        create_gemini_test_app_with_credential(jcode_provider_core::ResolvedCredential::ApiKey);
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut messages = vec![Message::user("Read the file")];
    let mut usage = jcode_provider_core::SimpleCompletionUsage::default();
    app.begin_kv_cache_request(&messages, &[], "system", "");
    usage.observe(Some(10_000), Some(5), None, None);
    usage.observe(None, Some(20), Some(6_000), None);
    usage.observe(None, Some(20), Some(4_000), Some(500));
    usage.observe(None, Some(20), Some(4_000), Some(500));
    local::finish_call_usage(&mut app, &mut usage);
    app.push_turn_footer(None);
    let first_cost = app.cost.total_cost;
    assert!(first_cost > 0.0);
    assert_eq!(app.display_token_totals(), Some((10_000, 20)));
    assert_eq!(app.token_accounting.total_cache_read_tokens, 4_000);
    assert_eq!(app.token_accounting.total_cache_creation_tokens, 500);

    messages.push(Message::tool_result("read-1", "contents", false));
    app.begin_kv_cache_request(&messages, &[], "system", "");
    usage.observe(Some(11_000), None, None, None);
    usage.observe(None, Some(30), None, None);
    app.queued_messages.push("Summarize it".into());
    local::finish_call_usage(&mut app, &mut usage);
    assert_eq!(app.display_token_totals(), Some((21_000, 50)));
    assert_eq!(app.streaming.streaming_cache_read_tokens, None);
    let second_cost = app.cost.total_cost;
    assert!(second_cost > first_cost);

    assert!(app.prepare_queued_local_turn().0);
    // Upstream made clear_live_usage_state a whole-transcript discard that
    // also zeroes the session cost; begin_kv_cache_request marks the call.
    messages.push(Message::user("Summarize it"));
    app.begin_kv_cache_request(&messages, &[], "system", "");
    usage.observe(Some(10_000), Some(20), Some(4_000), Some(500));
    local::finish_call_usage(&mut app, &mut usage);
    app.push_turn_footer(None);
    local::finish_call_usage(&mut app, &mut usage);
    local::finish_turn(&mut app);
    assert_eq!(app.display_token_totals(), Some((31_000, 70)));
    assert_eq!(app.token_accounting.total_cache_read_tokens, 8_000);
    assert_eq!(app.token_accounting.total_cache_creation_tokens, 1_000);
    assert!(
        (app.cost.total_cost - second_cost - first_cost).abs() < 1e-6,
        "total {} second {second_cost} first {first_cost}",
        app.cost.total_cost
    );

    // A cancelled call must not charge the retained context. A subsequent
    // output-only report must not reuse that context as input either.
    app.begin_kv_cache_request(&messages, &[], "system", "");
    local::finish_call_usage(&mut app, &mut usage);
    assert_eq!(app.display_token_totals(), Some((31_000, 70)));
    app.begin_kv_cache_request(&messages, &[], "system", "");
    usage.observe(None, Some(7), None, None);
    local::finish_call_usage(&mut app, &mut usage);
    assert_eq!(app.display_token_totals(), Some((31_000, 77)));
    assert_eq!(app.token_accounting.total_cache_read_tokens, 8_000);
    assert!(app.kv_cache.current_api_usage_recorded);
}

#[test]
fn remote_history_without_usage_keeps_only_same_session_tokens() {
    let home = tempfile::tempdir().unwrap();
    let _pin = crate::storage::pin_jcode_dir_to(home.path().to_owned());
    let mut app = cache_accounting_openai_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    app.handle_server_event(rewind_recovery::empty_history(1, "first"), &mut remote);
    cache_usage_event(&mut app, &mut remote, 10_000, 4_000);
    app.handle_server_event(rewind_recovery::empty_history(2, "first"), &mut remote);
    assert_eq!(app.display_token_totals(), Some((10_000, 100)));
    assert_eq!(app.token_accounting.total_cache_read_tokens, 4_000);
    app.handle_server_event(rewind_recovery::empty_history(3, "second"), &mut remote);
    assert_eq!(app.display_token_totals(), None);
    assert_eq!(app.token_accounting.total_cache_read_tokens, 0);
    cache_usage_event(&mut app, &mut remote, 700, 0);
    assert_eq!(app.display_token_totals(), Some((700, 100)));

    app.handle_server_event(
        crate::protocol::ServerEvent::SessionId {
            session_id: "third".into(),
        },
        &mut remote,
    );
    app.handle_server_event(rewind_recovery::empty_history(4, "third"), &mut remote);
    assert_eq!(app.display_token_totals(), None);
}

#[test]
fn cache_accounting_cancelled_request_without_usage_keeps_previous_cache_state() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    for remote_mode in [false, true] {
        let mut app = create_test_app();
        app.is_remote = remote_mode;
        if remote_mode {
            app.runtime_mode = AppRuntimeMode::RemoteClient;
            app.remote_provider_name = Some("Claude".to_string());
            app.remote_provider_model = Some("claude-opus-5-5".to_string());
        }
        let first = vec![Message::user("first")];
        app.begin_kv_cache_request(&first, &[], "system", "");
        app.apply_stream_usage_input_report(Some(314), Some(587_580), Some(1_055));
        app.push_turn_footer(Some(1.0));
        let completed_at = app
            .kv_cache
            .kv_cache_baseline
            .as_ref()
            .unwrap()
            .completed_at;
        let last_api = app.last_api_completed;
        let last_prompt = app.last_turn_input_tokens;
        let total_prompt = app.token_accounting.total_cache_prompt_tokens;
        let next_expected = app.token_accounting.cache_next_optimal_input_tokens;

        let mut next = first;
        next.push(Message::user("cancelled before provider stream opened"));
        if remote_mode {
            app.begin_remote_kv_cache_request(App::kv_cache_request_signature(
                &next,
                &[],
                "system",
                "",
            ));
        } else {
            app.begin_kv_cache_request(&next, &[], "system", "");
        }
        assert!(app.streaming.streaming_usage_call_reset_pending);
        assert!(!app.record_completed_stream_cache_usage());
        assert!(!app.has_streaming_footer_stats());
        assert_eq!(app.build_turn_footer(None), None);
        assert_eq!(
            app.build_turn_footer(Some(2.0)),
            Some(Message::format_duration(2_000))
        );
        if remote_mode {
            app.current_message_id = Some(42);
            app.is_processing = true;
            app.streaming.streaming_text = "partial response without a usage report".to_string();
            let mut remote = crate::tui::backend::RemoteConnection::dummy();
            app.handle_server_event(crate::protocol::ServerEvent::Done { id: 42 }, &mut remote);
        } else {
            app.push_turn_footer(Some(2.0));
        }
        assert!(app.kv_cache.kv_cache_miss_samples.is_empty());
        assert_eq!(
            app.kv_cache
                .kv_cache_baseline
                .as_ref()
                .unwrap()
                .completed_at,
            completed_at
        );
        assert_eq!(
            app.token_accounting.cache_next_optimal_input_tokens,
            next_expected
        );
        assert_eq!(app.token_accounting.total_cache_prompt_tokens, total_prompt);
        assert_eq!(app.last_api_completed, last_api);
        assert_eq!(app.last_turn_input_tokens, last_prompt);
        assert!(!app.kv_cache.current_api_usage_recorded);
    }
}

#[test]
fn cache_accounting_claude_reuses_written_boundary_not_uncached_tail() {
    let mut app = create_test_app();
    let first = vec![Message::user("first")];
    app.begin_kv_cache_request(&first, &[], "system", "");
    app.streaming.streaming_input_tokens = 2_482;
    app.streaming.streaming_cache_read_tokens = Some(615_629);
    app.streaming.streaming_cache_creation_tokens = Some(1_375);
    assert!(record_reported_test_cache_usage(&mut app));
    assert_eq!(app.token_accounting.last_cache_prompt_tokens, Some(619_486));
    assert_eq!(
        app.token_accounting.cache_next_optimal_input_tokens,
        Some(617_004)
    );
    assert_eq!(
        app.kv_cache
            .kv_cache_baseline
            .as_ref()
            .unwrap()
            .input_tokens,
        617_004
    );

    let mut second = first;
    second.push(Message::user("next"));
    app.begin_kv_cache_request(&second, &[], "system", "");
    app.kv_cache.current_api_usage_recorded = false;
    app.streaming.streaming_input_tokens = 283;
    app.streaming.streaming_cache_read_tokens = Some(617_004);
    app.streaming.streaming_cache_creation_tokens = Some(3_248);
    assert!(record_reported_test_cache_usage(&mut app));
    assert!(app.kv_cache.kv_cache_miss_samples.is_empty());
    assert_eq!(
        app.token_accounting.last_cache_optimal_input_tokens,
        Some(617_004)
    );

    second.push(Message::user("third"));
    app.begin_kv_cache_request(&second, &[], "system", "");
    app.kv_cache.current_api_usage_recorded = false;
    app.streaming.streaming_cache_read_tokens = Some(620_252 - 1_782);
    app.streaming.streaming_cache_creation_tokens = Some(2_000);
    assert!(record_reported_test_cache_usage(&mut app));
    assert_eq!(app.kv_cache.kv_cache_miss_samples.len(), 1);
    assert_eq!(app.kv_cache.kv_cache_miss_samples[0].missed_tokens, 1_782);
    assert_eq!(
        app.kv_cache.kv_cache_miss_samples[0].reason,
        KvCacheMissReason::LowRead
    );
}

#[test]
fn cache_accounting_remote_late_claude_usage_keeps_reusable_boundary() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    let mut app = create_test_app();
    app.is_remote = true;
    app.runtime_mode = AppRuntimeMode::RemoteClient;
    app.remote_provider_name = Some("Claude".to_string());
    app.remote_provider_model = Some("claude-opus-5-5".to_string());
    for write in [1_000, 1_375] {
        app.handle_server_event(
            crate::protocol::ServerEvent::TokenUsage {
                response_only: false,
                prompt_tokens: None,
                pricing: None,
                cache_write_ttls: None,
                effective_budget: None,
                input: 2_482,
                output: 100,
                cache_read_input: Some(615_629),
                cache_creation_input: Some(write),
            },
            &mut remote,
        );
    }
    assert_eq!(
        app.kv_cache
            .kv_cache_baseline
            .as_ref()
            .unwrap()
            .input_tokens,
        617_004
    );
    assert_eq!(
        app.token_accounting.cache_next_optimal_input_tokens,
        Some(617_004)
    );
    assert_eq!(app.last_turn_input_tokens, Some(619_486));
    // A late correction after compaction must not resurrect an old expectation.
    app.handle_compaction_event(crate::compaction::CompactionEvent {
        trigger: "semantic".to_string(),
        pre_tokens: Some(619_486),
        post_tokens: Some(20_000),
        tokens_saved: None,
        duration_ms: None,
        messages_dropped: None,
        messages_compacted: Some(10),
        summary_chars: Some(100),
        active_messages: Some(3),
    });
    app.handle_server_event(
        crate::protocol::ServerEvent::TokenUsage {
            response_only: false,
            prompt_tokens: None,
            pricing: None,
            cache_write_ttls: None,
            effective_budget: None,
            input: 2_482,
            output: 101,
            cache_read_input: Some(615_629),
            cache_creation_input: Some(1_375),
        },
        &mut remote,
    );
    assert!(app.kv_cache.kv_cache_baseline.is_none());
    assert!(
        app.token_accounting
            .cache_next_optimal_input_tokens
            .is_none()
    );
}

/// Gemini is priced only from the models.dev catalog; there are no generic rates.
fn seed_gemini_pricing(home: &std::path::Path) {
    crate::storage::write_json(
        &home.join("cache/models_dev_pricing.json"),
        &serde_json::json!({
            "cached_at_unix_secs": u64::MAX,
            "providers": {"google": {"gemini-2.5-pro": {
                "input_usd_per_mtok": 1.25, "output_usd_per_mtok": 10.0,
                "cache_read_usd_per_mtok": 0.31, "cache_write_usd_per_mtok": 1.625
            }}}
        }),
    )
    .unwrap();
}

fn cache_accounting_openai_app() -> App {
    let mut app = create_test_app();
    app.is_remote = true;
    app.runtime_mode = AppRuntimeMode::RemoteClient;
    app.remote_provider_name = Some("OpenAI".to_string());
    app.remote_provider_model = Some("gpt-5.6".to_string());
    app.remote_resolved_credential = Some(jcode_provider_core::ResolvedCredential::ApiKey);
    app
}

fn cache_accounting_stats(app: &mut App) -> String {
    assert!(super::state_ui::handle_info_command(app, "/cache stats"));
    app.display_messages().last().unwrap().content.clone()
}

fn cache_usage_event(
    app: &mut App,
    remote: &mut crate::tui::backend::RemoteConnection,
    input: u64,
    read: u64,
) {
    app.handle_server_event(
        crate::protocol::ServerEvent::TokenUsage {
            response_only: false,
            prompt_tokens: None,
            pricing: None,
            cache_write_ttls: None,
            effective_budget: None,
            input,
            output: 100,
            cache_read_input: Some(read),
            cache_creation_input: Some(0),
        },
        remote,
    );
}

#[path = "cache_prompt_accounting/cache_reports.rs"]
mod cache_reports;
#[path = "cache_prompt_accounting/cache_yield.rs"]
mod cache_yield;
#[path = "cache_prompt_accounting/provider_usage.rs"]
mod provider_usage;

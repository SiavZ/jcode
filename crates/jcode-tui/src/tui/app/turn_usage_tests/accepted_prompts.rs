// Purpose: Check which usage reports may set the context size, cache baseline or price of an inline turn.
// Invariants: Silent, contradictory and late reports leave the last accepted prompt in place.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/turn_usage_tests/accepted_prompts.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/session/record.rs
// ├── crates/jcode-base/src/session/usage.rs
// ├── crates/jcode-base/src/session_telemetry.rs
// ├── crates/jcode-compaction-core/src/lib.rs
// ├── crates/jcode-message-types/src/cache.rs
// ├── crates/jcode-message-types/src/conversation.rs
// ├── crates/jcode-message-types/src/stream.rs
// ├── crates/jcode-provider-core/src/completion_usage.rs
// ├── crates/jcode-tui/src/tui/app/cache_request.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state.rs
// ├── crates/jcode-tui/src/tui/app/misc_ui.rs
// ├── crates/jcode-tui/src/tui/app/misc_ui/throughput.rs
// ├── crates/jcode-tui/src/tui/app/model_context_budget.rs
// ├── crates/jcode-tui/src/tui/app/session_usage.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_debug_socket.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime_turn_stats.rs
// ├── crates/jcode-tui/src/tui/app/turn.rs
// ├── crates/jcode-tui/src/tui/app/turn_receipts.rs
// ├── crates/jcode-tui/src/tui/app/turn_recovery_tests.rs
// ├── crates/jcode-tui/src/tui/app/turn_usage_tests.rs
// ├── crates/jcode-tui/src/tui/backend/debug_events.rs
// ├── external: anyhow [test]
// ├── external: futures [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn inline_usage_silent_output_only_and_zero_have_distinct_context_and_debug_evidence()
-> Result<()> {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new()?;
    for (input, output) in [
        (None, None),
        (None, Some(9)),
        (None, Some(0)),
        (Some(0), Some(0)),
    ] {
        let mut events = vec![StreamEvent::TextDelta("answer".into()), end()];
        if output.is_some() {
            events.push(report(input, output));
        }
        let (mut app, _) = fixture(&Script::new(Mode::Raw, events)).await;
        seed_prompt(&mut app).await;
        let mut debug = app.enable_debug_socket();
        let mut keys = futures::stream::pending();
        app.run_inline_turn(wait::InlineView::default(), &mut keys, None)
            .await?;
        assert_eq!(app.current_stream_context_tokens(), input);
        assert_eq!(app.last_turn_input_tokens, input);
        assert_eq!(
            app.registry
                .compaction()
                .read()
                .await
                .stats()
                .observed_input_tokens,
            input
        );
        assert_eq!(
            crate::session_telemetry::load_context(&app.session).map(|v| v.context_tokens),
            input
        );
        assert!(app.last_api_completed.is_none() && app.kv_cache.kv_cache_baseline.is_none());
        assert!(
            app.token_accounting
                .cache_next_optimal_input_tokens
                .is_none()
        );
        assert_eq!(app.cost.tokens_partial(), input.is_none());
        assert_eq!(
            app.observed_session_tokens(),
            (777, 8 + output.unwrap_or(0))
        );
        let mut updates = vec![];
        while let Ok(event) = debug.try_recv() {
            if let DebugEvent::TokenUsage {
                input_tokens,
                output_tokens,
                cache_read_input_tokens,
                cache_creation_input_tokens,
            } = event
            {
                updates.push((
                    input_tokens,
                    output_tokens,
                    cache_read_input_tokens,
                    cache_creation_input_tokens,
                ));
            }
        }
        assert_eq!(updates, vec![(input, output, None, None)]);
        let snapshot = serde_json::to_value(app.create_debug_snapshot())?;
        assert_eq!(snapshot["input_tokens"], serde_json::json!(input));
        assert_eq!(snapshot["output_tokens"], serde_json::json!(output));
        assert!(snapshot["cache_read_input_tokens"].is_null());
    }
    Ok(())
}

#[tokio::test]
async fn inline_usage_only_checked_prompts_seed_context_or_cache() -> Result<()> {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new()?;
    for (inclusive, input, read, write, expected) in [
        (true, Some(5), 9, 0, None),
        (false, Some(10), 1, u64::MAX, None),
        (false, None, 6, 2, None),
        (false, Some(30), 0, 0, Some(30)),
        (false, Some(0), 6, 2, Some(8)),
    ] {
        let events = vec![
            StreamEvent::InputIncludesCache(inclusive),
            StreamEvent::TokenUsage {
                input_tokens: input,
                output_tokens: Some(3),
                cache_read_input_tokens: Some(read),
                cache_creation_input_tokens: Some(write),
            },
            StreamEvent::TextDelta("answer".into()),
            end(),
        ];
        let (mut app, _) = fixture(&Script::new(Mode::Raw, events)).await;
        seed_prompt(&mut app).await;
        app.run_inline_turn(
            wait::InlineView::default(),
            &mut futures::stream::pending(),
            None,
        )
        .await?;
        assert_eq!(app.current_stream_context_tokens(), expected);
        assert_eq!(app.last_turn_input_tokens, expected);
        assert_eq!(
            app.registry
                .compaction()
                .read()
                .await
                .stats()
                .observed_input_tokens,
            expected
        );
        assert_eq!(
            crate::session_telemetry::load_context(&app.session).map(|v| v.context_tokens),
            expected
        );
        assert_eq!(app.cost.tokens_partial(), expected.is_none());
        assert_eq!(app.token_accounting.total_cache_read_tokens, 77 + read);
        assert_eq!(app.token_accounting.total_cache_creation_tokens, write);
        assert_eq!(app.token_accounting.last_cache_prompt_tokens, expected);
        let reusable = expected == Some(8);
        assert_eq!(app.kv_cache.kv_cache_baseline.is_some(), reusable);
        assert_eq!(app.last_api_completed.is_some(), reusable);
        assert_eq!(
            app.token_accounting.cache_next_optimal_input_tokens,
            reusable.then_some(8)
        );
        if expected.is_none() {
            assert!(
                app.info_widget_data()
                    .cache_hit_info
                    .unwrap()
                    .hit_ratio()
                    .is_none()
            );
            assert_eq!(
                app.observed_session_tokens(),
                (777 + input.unwrap_or(8), 11)
            );
            assert!(app.session.token_usage_totals().partial);
        }
    }
    Ok(())
}

#[tokio::test]
async fn inline_usage_mid_call_compaction_prevents_revival_not_settlement() -> Result<()> {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new()?;
    for late_output in [false, true] {
        let (mut app, _) = fixture(&Script::new(Mode::Raw, vec![])).await;
        seed_prompt(&mut app).await;
        let request = receipts::InlineRequest::capture(&app);
        app.begin_kv_cache_request(&[Message::user("long prompt")], &[], "system", "");
        let mut usage = jcode_provider_core::SimpleCompletionUsage {
            request_provider: Some("inline-test".into()),
            input_includes_cache: Some(false),
            ..Default::default()
        };
        usage.observe(Some(20), Some(4), Some(30), None);
        app.preview_local_usage(&usage);
        app.handle_compaction_event(crate::compaction::CompactionEvent {
            trigger: "semantic".into(),
            pre_tokens: Some(777),
            post_tokens: Some(12),
            tokens_saved: None,
            duration_ms: None,
            messages_dropped: None,
            messages_compacted: Some(3),
            summary_chars: Some(12),
            active_messages: Some(2),
        });
        if late_output {
            usage.observe(None, Some(6), None, None);
            app.preview_local_usage(&usage);
        }
        assert_eq!(app.current_stream_context_tokens(), None);
        app.observe_local_receipt(Some(125_000_000));
        let stored = app
            .finish_inline_attempt(usage, true, &request, Duration::from_secs(2))
            .await
            .unwrap();
        app.push_turn_footer(None);
        assert_eq!(stored.prompt_tokens, Some(50));
        assert_eq!(stored.metered_cost_nanos, Some(125_000_000));
        assert_eq!(
            app.observed_session_tokens(),
            (827, if late_output { 14 } else { 12 })
        );
        assert_eq!(app.token_accounting.total_cache_read_tokens, 107);
        assert_eq!(app.current_stream_context_tokens(), None);
        assert!(!app.cost.tokens_partial() && app.cost.price_available());
        assert!(app.last_api_completed.is_none() && app.kv_cache.kv_cache_baseline.is_none());
        assert!(
            app.token_accounting
                .cache_next_optimal_input_tokens
                .is_none()
        );
        assert!(
            app.registry
                .compaction()
                .read()
                .await
                .stats()
                .observed_input_tokens
                .is_none()
        );
        assert!(crate::session_telemetry::load_context(&app.session).is_none());
    }
    Ok(())
}

#[tokio::test]
async fn inline_usage_late_receipt_never_prices_incomplete_history_or_duplicates() -> Result<()> {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new()?;
    for (receipt, counters, duplicate) in [
        (Some(0), None, false),
        (Some(125_000_000), Some(9), false),
        (None, Some(9), false),
        (Some(125_000_000), None, true),
    ] {
        let mut events = vec![
            StreamEvent::TextDelta("answer".into()),
            end(),
            StreamEvent::MeteredCost(receipt),
        ];
        if duplicate {
            events.push(StreamEvent::MeteredCost(receipt));
        }
        if counters.is_some() {
            events.push(report(None, counters));
        }
        let (mut app, result) = run(&Script::new(Mode::Raw, events), 0, 1).await;
        result?;
        let priced = receipt.is_some() && !duplicate;
        assert_eq!(app.cost.price_available(), priced);
        assert_eq!(app.cost.priced, priced);
        assert_eq!(
            app.cost.total_cost,
            if priced {
                receipt.unwrap() as f64 / 1e9
            } else {
                0.0
            }
        );
        assert_eq!(app.cost.observed_tokens, counters.is_some());
        assert!(app.cost.tokens_partial());
        assert!(app.compute_streaming_tps().is_none());
        let footer = app.build_turn_footer(None).unwrap();
        assert!(footer.contains("partial usage"));
        assert_eq!(footer.contains("at API rates"), priced);
        assert_eq!(footer.contains("unpriced"), receipt.is_none());
        let totals = Session::load(&app.session.id)?.token_usage_totals();
        assert!(totals.partial && totals.metered_cost_nanos.is_none());
    }
    let events = vec![
        StreamEvent::TextDelta("answer".into()),
        end(),
        StreamEvent::MeteredCost(Some(250_000_000)),
        StreamEvent::CacheWriteTtls(crate::message::CacheWriteTtls {
            five_minutes: 0,
            one_hour: 0,
        }),
        report(Some(12), Some(3)),
    ];
    let (app, result) = run(&Script::new(Mode::Raw, events), 0, 1).await;
    result?;
    assert_eq!(app.cost.total_cost, 0.25);
    assert_eq!(app.observed_session_tokens(), (12, 3));
    assert_eq!(
        app.session.token_usage_totals().complete_cost_nanos(),
        Some(250_000_000)
    );
    Ok(())
}

// Purpose: Check usage totals, context and debug events of inline turns across failures and rollbacks.
// Invariants: Each attempt settles exactly once. Previews never replace observed usage.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/turn_usage_tests.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/session_telemetry.rs
// ├── crates/jcode-message-types/src/conversation.rs
// ├── crates/jcode-message-types/src/stream.rs
// ├── crates/jcode-tool-types/src/recovery.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/cache_request.rs
// ├── crates/jcode-tui/src/tui/app/input/submission.rs
// ├── crates/jcode-tui/src/tui/app/model_context_budget.rs
// ├── crates/jcode-tui/src/tui/app/session_usage.rs
// ├── crates/jcode-tui/src/tui/app/session_usage/open_call.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_debug_socket.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime_turn_stats.rs
// ├── crates/jcode-tui/src/tui/app/turn.rs
// ├── crates/jcode-tui/src/tui/app/turn_recovery_tests.rs
// ├── crates/jcode-tui/src/tui/app/turn_usage_tests/accepted_prompts.rs
// ├── crates/jcode-tui/src/tui/app/turn_wait.rs
// ├── crates/jcode-tui/src/tui/backend/debug_events.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── external: anyhow [test]
// ├── external: futures [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;
use crate::tui::TuiState;
use crate::tui::backend::DebugEvent;

fn report(input_tokens: Option<u64>, output_tokens: Option<u64>) -> StreamEvent {
    StreamEvent::TokenUsage {
        input_tokens,
        output_tokens,
        cache_read_input_tokens: None,
        cache_creation_input_tokens: None,
    }
}

async fn seed_prompt(app: &mut App) -> Instant {
    app.begin_kv_cache_request(&[Message::user("previous")], &[], "system", "");
    app.apply_stream_usage_input_report(Some(700), Some(77), None);
    app.cost.remote_call.prompt_tokens = Some(777);
    app.add_live_tokens(700, 8);
    app.push_turn_footer(None);
    app.registry
        .compaction()
        .write()
        .await
        .update_observed_input_tokens(777);
    crate::session_telemetry::save_context(&app.session, 777, None, "inline-test", None, None);
    app.kv_cache
        .kv_cache_baseline
        .as_ref()
        .unwrap()
        .completed_at
}

async fn assert_previous_prompt(app: &App, original: Instant) {
    assert_eq!(app.current_stream_context_tokens(), Some(777));
    assert_eq!(app.streaming.streaming_cache_read_tokens, Some(77));
    assert_eq!(
        app.kv_cache
            .kv_cache_baseline
            .as_ref()
            .unwrap()
            .completed_at,
        original
    );
    assert_eq!(
        app.registry
            .compaction()
            .read()
            .await
            .stats()
            .observed_input_tokens,
        Some(777)
    );
    assert_eq!(
        crate::session_telemetry::load_context(&app.session)
            .unwrap()
            .context_tokens,
        777
    );
}

#[tokio::test]
async fn inline_usage_real_submission_preserves_context_not_request_counters() -> Result<()> {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new()?;
    let (mut app, _) = fixture(&Script::new(Mode::Raw, vec![start("inline_probe"), end()])).await;
    let original = seed_prompt(&mut app).await;
    app.cost
        .remote_call
        .usage
        .observe(Some(700), Some(8), Some(77), None);
    app.is_processing = false;
    app.input = "continue with this request".into();
    app.cursor_pos = app.input.len();
    let mut debug = app.enable_debug_socket();
    app.submit_input();
    assert!(app.pending_turn);
    assert_previous_prompt(&app, original).await;
    assert_eq!(app.streaming_tokens(), (0, 0));
    assert_eq!(app.streaming_cache_tokens(), (None, None));
    assert!(app.cost.remote_call.usage.is_empty());
    assert!(app.build_turn_footer(None).is_none());
    assert!(
        std::iter::from_fn(|| debug.try_recv().ok()).any(|event| matches!(
            event,
            DebugEvent::TokenUsage {
                input_tokens: None,
                output_tokens: None,
                ..
            }
        ))
    );
    let error = app
        .run_inline_turn(
            wait::InlineView::default(),
            &mut futures::stream::pending(),
            None,
        )
        .await
        .unwrap_err();
    assert!(error.to_string().contains(INFERENCE_NO_REPLAY));
    assert_previous_prompt(&app, original).await;
    assert_eq!(app.observed_session_tokens(), (777, 8));
    Ok(())
}

#[tokio::test]
async fn inline_usage_cancelling_native_or_recovery_wait_settles_exactly_once() -> Result<()> {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new()?;
    for trigger in [native(), fault()] {
        for (counters, receipt) in [(false, false), (true, true), (false, true)] {
            let mut frames = Vec::new();
            if counters {
                frames.push(report(Some(23), Some(4)));
            }
            if receipt {
                frames.push(StreamEvent::MeteredCost(Some(250_000_000)));
            }
            frames.push(trigger.clone());
            let mut script = Script::new(Mode::Raw, frames);
            let (sender, mut rx) = tokio::sync::mpsc::channel(1);
            script.sender = Some(sender);
            let (keys, mut events) = futures::channel::mpsc::unbounded();
            script.cancel_at_wait = Some(keys);
            let (mut app, effects) = fixture(&script).await;
            let original = seed_prompt(&mut app).await;
            tokio::time::timeout(
                Duration::from_secs(3),
                app.run_inline_turn(wait::InlineView::default(), &mut events, None),
            )
            .await??;
            assert!(rx.try_recv().is_err());
            assert_eq!(effects.0.load(Ordering::SeqCst), 0);
            assert_eq!(script.requests.load(Ordering::SeqCst), 1);
            assert!(
                app.display_messages
                    .iter()
                    .any(|row| row.content == "Interrupted")
            );
            assert_previous_prompt(&app, original).await;
            assert_eq!(
                app.observed_session_tokens(),
                if counters { (800, 12) } else { (777, 8) }
            );
            assert_eq!(app.cost.total_cost, if receipt { 0.25 } else { 0.0 });
            assert_eq!(app.cost.priced, receipt);
            assert!(app.cost.price_available());
            assert_eq!(app.cost.tokens_partial(), receipt && !counters);
            assert!(!app.session.has_omitted_response_since(0));
        }
    }
    Ok(())
}

#[tokio::test]
async fn inline_usage_validates_tool_stream_before_replacing_the_previous_prompt() -> Result<()> {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new()?;
    for tail in [
        vec![start("inline_probe"), end()],
        vec![
            start("inline_probe"),
            StreamEvent::ToolUseEnd,
            StreamEvent::MessageEnd {
                stop_reason: Some("max_tokens".into()),
            },
        ],
        vec![
            StreamEvent::ToolResult {
                tool_use_id: "orphan".into(),
                content: "ran".into(),
                is_error: false,
            },
            end(),
        ],
    ] {
        for observed in [false, true] {
            let mut events = Vec::new();
            if observed {
                events.extend([
                    report(Some(12), Some(3)),
                    StreamEvent::MeteredCost(Some(125_000_000)),
                ]);
            }
            events.extend(tail.clone());
            let (mut app, effects) = fixture(&Script::new(Mode::Raw, events)).await;
            let original = seed_prompt(&mut app).await;
            let mut input = futures::stream::pending();
            let error = app
                .run_inline_turn(wait::InlineView::default(), &mut input, None)
                .await
                .unwrap_err();
            assert!(error.to_string().contains(INFERENCE_NO_REPLAY), "{error:#}");
            assert_eq!(effects.0.load(Ordering::SeqCst), 0);
            assert_previous_prompt(&app, original).await;
            assert_eq!(app.cost.total_cost, if observed { 0.125 } else { 0.0 });
            assert_eq!(
                app.observed_session_tokens(),
                if observed { (789, 11) } else { (777, 8) }
            );
            assert!(!app.cost.tokens_partial());
            assert!(!app.session.has_omitted_response_since(0));
        }
    }
    Ok(())
}

#[tokio::test]
async fn inline_usage_failed_relay_start_does_not_poison_complete_totals() -> Result<()> {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new()?;
    for events in [vec![fault()], vec![rollback(), fault()]] {
        let (mut app, _) = fixture(&Script::new(Mode::Relay, events)).await;
        let original = seed_prompt(&mut app).await;
        app.cost.priced = true;
        app.cost.total_cost = 0.25;
        let mut input = futures::stream::pending();
        assert!(
            app.run_inline_turn(wait::InlineView::default(), &mut input, None)
                .await
                .is_err()
        );
        assert_previous_prompt(&app, original).await;
        assert!(!app.cost.remote_call.response_only);
        app.mark_stream_usage_call_boundary();
        assert!(app.cost.price_available() && !app.cost.tokens_partial());
        assert_eq!(app.cost.total_cost, 0.25);
        assert_eq!(app.observed_session_tokens(), (777, 8));
    }
    Ok(())
}

#[tokio::test]
async fn inline_usage_terminal_error_settles_observed_attempt_not_preview() -> Result<()> {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new()?;
    let script = Script::new(
        Mode::Raw,
        vec![
            report(Some(12), Some(3)),
            StreamEvent::MeteredCost(Some(125_000_000)),
            StreamEvent::ServingAccount {
                account_key: "fixture".into(),
            },
            end(),
        ],
    );
    let (mut app, _) = fixture(&script).await;
    let original = seed_prompt(&mut app).await;
    let view = wait::InlineView {
        fail_after_receipt: true,
        ..Default::default()
    };
    let error = app
        .run_inline_turn(view, &mut futures::stream::pending(), None)
        .await
        .unwrap_err();
    assert_eq!(error.to_string(), "terminal disconnected");
    assert_previous_prompt(&app, original).await;
    assert_eq!(app.observed_session_tokens(), (789, 11));
    assert_eq!(app.cost.total_cost, 0.125);
    assert_eq!(app.streaming.response_output.pending_cost, 0.0);
    Ok(())
}

#[tokio::test]
async fn inline_usage_rollback_resets_debug_but_keeps_each_attempt_cost() -> Result<()> {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new()?;
    let events = vec![
        report(Some(20), Some(3)),
        StreamEvent::MeteredCost(Some(125_000_000)),
        rollback(),
        StreamEvent::MeteredCost(Some(250_000_000)),
        start("inline_probe"),
        end(),
    ];
    let (mut app, _) = fixture(&Script::new(Mode::Raw, events)).await;
    let original = seed_prompt(&mut app).await;
    let mut debug = app.enable_debug_socket();
    assert!(
        app.run_inline_turn(
            wait::InlineView::default(),
            &mut futures::stream::pending(),
            None
        )
        .await
        .is_err()
    );
    assert_previous_prompt(&app, original).await;
    assert_eq!(app.observed_session_tokens(), (797, 11));
    assert_eq!(app.cost.total_cost, 0.375);
    assert!(app.cost.price_available() && app.cost.tokens_partial());
    let mut updates = vec![];
    while let Ok(event) = debug.try_recv() {
        if let DebugEvent::TokenUsage {
            input_tokens,
            output_tokens,
            ..
        } = event
        {
            updates.push((input_tokens, output_tokens));
        }
    }
    assert_eq!(updates, vec![(Some(20), Some(3)), (None, None)]);
    Ok(())
}

#[path = "turn_usage_tests/accepted_prompts.rs"]
mod accepted_prompts;

// Purpose: Check that inline turns keep the price and counters of each response receipt.
// Invariants: Only the last response prices its message. A missing receipt leaves a gap, not an invented message.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/turn_recovery_tests/response_receipts.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/session/record.rs
// ├── crates/jcode-base/src/session/usage.rs
// ├── crates/jcode-base/src/session_telemetry.rs
// ├── crates/jcode-message-types/src/stream.rs
// ├── crates/jcode-tui/src/tui/app/misc_ui/throughput.rs
// ├── crates/jcode-tui/src/tui/app/session_usage.rs
// ├── crates/jcode-tui/src/tui/app/turn.rs
// ├── crates/jcode-tui/src/tui/app/turn_recovery_tests.rs
// ├── external: anyhow [test]
// ├── external: futures [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn receipt_history_inline_mirror_keeps_only_last_response_pricing() -> Result<()> {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new()?;
    for (receipts, nanos, unpriced, partial) in [
        (vec![], None, false, false),
        (vec![Some(0)], Some(0), false, false),
        (vec![Some(123)], Some(123), false, false),
        (vec![None], None, true, false),
        (vec![None, Some(123)], None, false, true),
    ] {
        let events = receipts
            .into_iter()
            .map(StreamEvent::MeteredCost)
            .chain([
                StreamEvent::InputIncludesCache(false),
                StreamEvent::TokenUsage {
                    input_tokens: Some(200),
                    output_tokens: Some(20),
                    cache_read_input_tokens: Some(30),
                    cache_creation_input_tokens: Some(10),
                },
                StreamEvent::TextDelta("answer".into()),
                end(),
            ])
            .collect();
        let (mut app, result) = run(&Script::new(Mode::Relay, events), 0, 1).await;
        result?;
        let session = Session::load(&app.session.id)?;
        let usage = session
            .messages
            .last()
            .and_then(|m| m.token_usage.as_ref())
            .unwrap();
        assert!(usage.response_only);
        assert_eq!(usage.request_elapsed_ms, None);
        assert_eq!(app.compute_streaming_tps(), None);
        assert_eq!(usage.partial, partial);
        assert_eq!(usage.unpriced, unpriced);
        assert_eq!(usage.metered_cost_nanos, nanos);
        assert_eq!(usage.prompt_tokens, Some(240));
        assert_eq!(
            crate::session_telemetry::load_context(&session)
                .unwrap()
                .context_tokens,
            240
        );
        assert!(session.token_usage_totals().partial);
        assert_eq!(session.token_usage_totals().metered_cost_nanos, None);
        assert_eq!(app.cost.total_cost, 0.0);
        assert!(app.cost.tokens_partial() && !app.cost.price_available());
        app.session = session;
        app.restore_local_usage();
        assert_eq!(app.observed_session_tokens(), (240, 20));
        assert!(app.cost.tokens_partial() && !app.cost.price_available());
    }
    Ok(())
}

#[tokio::test]
async fn omitted_response_history_inline_preserves_gap_without_a_fake_message() -> Result<()> {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new()?;
    for mode in [Mode::Raw, Mode::Relay] {
        let script = Script::new(mode, vec![end()]);
        let (mut app, _) = fixture(&script).await;
        let ids = |session: &Session| {
            session
                .messages
                .iter()
                .map(|m| m.id.clone())
                .collect::<Vec<_>>()
        };
        let before = ids(&app.session);
        crate::session_telemetry::save_context(&app.session, 777, None, script.name(), None, None);
        let mut events = futures::stream::pending();
        app.run_inline_turn(wait::InlineView::default(), &mut events, None)
            .await?;
        assert!(crate::session_telemetry::load_context(&app.session).is_none());
        let restored = Session::load(&app.session.id)?;
        assert_eq!(script.requests.load(Ordering::SeqCst), 1);
        assert_eq!(ids(&restored), before, "{:?}", restored.messages);
        assert!(restored.has_omitted_response_after(before.last().unwrap()));
        assert!(restored.token_usage_totals().partial);
        assert!(!app.cost.price_available());
        assert_eq!(app.cost.remote_call.response_only, mode == Mode::Relay);
    }
    Ok(())
}

#[tokio::test]
async fn receipt_history_inline_round_uses_only_its_own_counters_and_price() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let tokens = |input_tokens, output_tokens| StreamEvent::TokenUsage {
        input_tokens,
        output_tokens,
        cache_read_input_tokens: None,
        cache_creation_input_tokens: None,
    };
    for (events, expected, partial, missing) in [
        (
            vec![StreamEvent::MeteredCost(Some(0)), tokens(Some(0), Some(0))],
            Some(0),
            false,
            false,
        ),
        (
            vec![
                tokens(Some(20), None),
                tokens(None, Some(15)),
                StreamEvent::MeteredCost(Some(125_000_000)),
            ],
            Some(125_000_000),
            false,
            false,
        ),
        (
            vec![
                tokens(Some(50), Some(80)),
                StreamEvent::MeteredCost(Some(7)),
                rollback(),
                tokens(Some(20), Some(15)),
                StreamEvent::MeteredCost(Some(6)),
            ],
            Some(6),
            false,
            false,
        ),
        (
            vec![tokens(Some(20), Some(15)), StreamEvent::MeteredCost(None)],
            None,
            false,
            false,
        ),
        (
            vec![tokens(Some(20), None), StreamEvent::MeteredCost(Some(4))],
            None,
            true,
            false,
        ),
        (
            vec![
                tokens(Some(20), Some(15)),
                StreamEvent::MeteredCost(Some(4)),
                StreamEvent::MeteredCost(Some(3)),
            ],
            None,
            true,
            false,
        ),
        (vec![StreamEvent::MeteredCost(None)], None, true, true),
    ] {
        let mut events = events;
        events.extend([StreamEvent::TextDelta("answer".into()), end()]);
        let (mut app, result) = run(&Script::new(Mode::Raw, events), 0, 1).await;
        result.unwrap();
        let session = Session::load(&app.session.id).unwrap();
        let totals = session.token_usage_totals();
        assert_eq!(totals.metered_cost_nanos, expected);
        assert_eq!(totals.partial, partial);
        assert_eq!(totals.messages_with_token_usage, usize::from(!missing));
        if !missing && expected != Some(0) {
            assert_eq!(totals.input_tokens, 20);
        }
        app.session = session;
        app.restore_local_usage();
        assert_eq!(app.cost.priced, expected.is_some());
        assert_eq!(app.cost.tokens_partial(), partial);
        assert_eq!(app.cost.total_cost, expected.unwrap_or(0) as f64 / 1e9);
        assert_eq!(app.cost.incomplete, expected.is_none());
        assert_eq!(
            app.observed_session_tokens(),
            (totals.input_tokens, totals.output_tokens)
        );
    }
}

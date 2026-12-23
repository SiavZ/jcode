// Purpose: Compare live and persisted token counts, cache TTLs and cost receipts across both turn loops.
// Invariants: Distinguish missing counts from zero, clear retry state and price only complete receipts.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent_tests/tool_streaming/usage.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/session_access.rs
// ├── crates/jcode-app-core/src/agent/turn_loops/driver.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc/driver.rs
// ├── crates/jcode-app-core/src/agent_tests/tool_streaming.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── external: std [test]
// └── external: tokio [test]
use super::*;
use crate::protocol::UsagePricingStatus;
use jcode_message_types::CacheWriteTtls;

fn token_report(
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    cache_read_input_tokens: Option<u64>,
    cache_creation_input_tokens: Option<u64>,
) -> StreamEvent {
    StreamEvent::TokenUsage {
        input_tokens,
        output_tokens,
        cache_read_input_tokens,
        cache_creation_input_tokens,
    }
}

#[derive(Debug, PartialEq, Eq)]
struct LiveUsage {
    input: u64,
    output: u64,
    prompt_tokens: Option<u64>,
    read: Option<u64>,
    write: Option<u64>,
    ttls: Option<CacheWriteTtls>,
    budget: Option<usize>,
    pricing: Option<UsagePricingStatus>,
}

async fn usage_round(
    streaming: bool,
    events: impl IntoIterator<Item = StreamEvent>,
    late_receipts: &[Option<u64>],
) -> (Option<crate::session::StoredTokenUsage>, Vec<LiveUsage>) {
    let (mut agent, provider, _) = setup().await;
    for event in events
        .into_iter()
        .chain([
            StreamEvent::TextDelta("done".into()),
            StreamEvent::MessageEnd {
                stop_reason: Some("end_turn".into()),
            },
        ])
        .chain(late_receipts.iter().copied().map(StreamEvent::MeteredCost))
    {
        provider.try_send(Ok(event)).unwrap();
    }
    drop(provider);
    let mut reports = Vec::new();
    if streaming {
        let (tx, mut rx) = tokio_mpsc::unbounded_channel();
        agent.run_turn_streaming_mpsc(tx).await.unwrap();
        while let Ok(event) = rx.try_recv() {
            if let ServerEvent::TokenUsage {
                input,
                output,
                response_only: false,
                prompt_tokens,
                cache_read_input,
                cache_creation_input,
                cache_write_ttls,
                effective_budget,
                pricing,
            } = event
            {
                reports.push(LiveUsage {
                    input,
                    output,
                    prompt_tokens,
                    read: cache_read_input,
                    write: cache_creation_input,
                    ttls: cache_write_ttls,
                    budget: effective_budget,
                    pricing,
                });
            }
        }
    } else {
        agent.run_turn(false).await.unwrap();
    }
    let restored = Session::load(agent.session_id()).unwrap();
    let assistant = restored
        .messages
        .into_iter()
        .find(|m| m.role == Role::Assistant)
        .unwrap();
    let latest = agent.last_usage();
    let row = assistant.token_usage.as_ref();
    assert_eq!(latest.prompt_tokens, row.and_then(|r| r.prompt_tokens));
    assert_eq!(
        latest.pricing == Some(UsagePricingStatus::Partial),
        row.is_none_or(|r| r.partial)
    );
    if let Some(UsagePricingStatus::Metered { nanos }) = latest.pricing {
        assert_eq!(row.and_then(|r| r.metered_cost_nanos), Some(nanos));
    }
    if let Some(last) = reports.last() {
        assert_eq!(latest.pricing, last.pricing);
        assert_eq!(latest.prompt_tokens, last.prompt_tokens);
    }
    (assistant.token_usage, reports)
}

#[tokio::test]
async fn both_agent_loops_preserve_absent_partial_and_zero_usage() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    for streaming in [false, true] {
        for (input, output, read, receipt, snapshots) in [
            (None, None, None, None, 1),
            (None, None, None, Some(123), 1),
            (None, Some(9), None, Some(123), 1),
            (Some(12), None, None, Some(123), 2),
            (None, None, Some(4), Some(123), 1),
            (Some(0), Some(0), Some(0), None, 2),
            (Some(12), Some(9), None, None, 2),
        ] {
            let mut events = Vec::new();
            // A discarded attempt cannot fill in an absent final output.
            if input.is_some() && output.is_none() {
                events.push(token_report(None, Some(42), None, None));
                events.push(StreamEvent::RetryRollback { attempt: 1, max: 2 });
            }
            // Providers can report output first and fill in the prompt later.
            if output.is_some() {
                events.push(token_report(None, output, None, None));
            }
            if input.is_some() || read.is_some() {
                events.push(token_report(input, None, read, None));
            }
            let partial = input.is_none() || output.is_none();
            // A receipt cannot fill in missing usage or make a partial report complete.
            let late = receipt.map(Some);
            let (stored, reports) = usage_round(streaming, events, late.as_slice()).await;
            assert_eq!(reports.len(), if streaming { snapshots } else { 0 });
            if input.is_none() && output.is_none() && read.is_none() {
                assert!(stored.is_none());
                if streaming {
                    let last = &reports[0];
                    assert_eq!((last.input, last.output, last.prompt_tokens), (0, 0, None));
                    assert_eq!(last.pricing, Some(UsagePricingStatus::Partial));
                }
                continue;
            }
            let usage = stored.unwrap();
            assert_eq!(usage.partial, partial);
            assert_eq!(usage.input_tokens, input.unwrap_or(0));
            assert_eq!(usage.output_tokens, output.unwrap_or(0));
            assert_eq!(usage.cache_read_input_tokens, read);
            assert_eq!(usage.prompt_tokens, input);
            assert!(usage.request_elapsed_ms.is_some());
            assert_eq!(usage.metered_cost_nanos, None);
            if streaming {
                let last = reports.last().unwrap();
                assert_eq!(last.input, input.unwrap_or(0));
                assert_eq!(last.output, output.unwrap_or(0));
                assert_eq!(last.prompt_tokens, usage.prompt_tokens);
                assert_eq!(last.read, read);
                assert_eq!(last.pricing, partial.then_some(UsagePricingStatus::Partial));
            }
        }
    }
}

#[tokio::test]
async fn both_agent_loops_price_only_complete_single_receipts() {
    use UsagePricingStatus::{Metered, Partial, Unpriced};
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let ttls = CacheWriteTtls {
        five_minutes: 4,
        one_hour: 3,
    };
    let price = Some(Metered { nanos: 123_456_789 });
    for streaming in [false, true] {
        for (early, late, expected) in [
            (vec![], vec![], vec![None]),
            (vec![Some(0)], vec![], vec![Some(Metered { nanos: 0 })]),
            (vec![None], vec![], vec![Some(Unpriced)]),
            (vec![], vec![Some(123_456_789)], vec![None, price]),
            (vec![], vec![None], vec![None, Some(Unpriced)]),
            (
                vec![Some(123_456_789)],
                vec![None],
                vec![price, Some(Partial)],
            ),
            (vec![], vec![Some(1), Some(1)], vec![None, Some(Partial)]),
            (vec![None, Some(2)], vec![], vec![Some(Partial)]),
        ] {
            let events = early.into_iter().map(StreamEvent::MeteredCost).chain([
                StreamEvent::CacheWriteTtls(ttls),
                StreamEvent::InputIncludesCache(false),
                token_report(Some(60), None, Some(20), Some(7)),
                // A placeholder zero cannot rewind the prompt count.
                token_report(Some(0), Some(9), None, None),
                // A stale report must not change cache classification either.
                token_report(Some(40), Some(7), Some(0), Some(0)),
            ]);
            let (stored, reports) = usage_round(streaming, events, &late).await;
            let stored = stored.unwrap();
            assert_eq!((stored.input_tokens, stored.output_tokens), (60, 9));
            assert_eq!(stored.cache_read_input_tokens, Some(20));
            assert_eq!(stored.cache_creation_input_tokens, Some(7));
            let terminal = *expected.last().unwrap();
            assert_eq!(stored.partial, terminal == Some(Partial));
            assert_eq!(
                stored.metered_cost_nanos,
                match terminal {
                    Some(Metered { nanos }) => Some(nanos),
                    _ => None,
                }
            );
            if streaming {
                assert_eq!(reports.len(), expected.len());
                let budget = reports[0].budget;
                assert!(budget.is_some());
                for (report, pricing) in reports.into_iter().zip(expected) {
                    assert_eq!(
                        report,
                        LiveUsage {
                            input: 60,
                            output: 9,
                            prompt_tokens: Some(87),
                            read: Some(20),
                            write: Some(7),
                            ttls: Some(ttls),
                            budget,
                            pricing,
                        }
                    );
                }
            }
        }
    }
}

#[tokio::test]
async fn both_agent_loops_use_only_the_current_worker_counter_layout() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    for streaming in [false, true] {
        for (inclusive, expected) in [
            (Some(true), Some(100)),
            (Some(false), Some(185)),
            (None, None),
        ] {
            let events = [
                StreamEvent::InputIncludesCache(true),
                token_report(Some(500), Some(80), None, None),
                StreamEvent::RetryRollback { attempt: 1, max: 2 },
                StreamEvent::UpstreamProvider {
                    provider: "openai".into(),
                },
            ]
            .into_iter()
            .chain(inclusive.map(StreamEvent::InputIncludesCache))
            .chain([
                token_report(Some(100), None, Some(80), Some(5)),
                token_report(None, Some(7), None, None),
            ]);
            let (row, reports) = usage_round(streaming, events, &[]).await;
            let usage = row.unwrap();
            assert_eq!(usage.prompt_tokens, expected);
            assert_eq!(usage.partial, expected.is_none());
            assert_eq!((usage.input_tokens, usage.output_tokens), (100, 7));
            assert_eq!(usage.cache_read_input_tokens, Some(80));
            assert_eq!(usage.cache_creation_input_tokens, Some(5));
            assert_eq!(usage.metered_cost_nanos, None);
            if streaming {
                assert_eq!(reports.last().unwrap().prompt_tokens, expected);
            }
        }
    }
}

#[tokio::test]
async fn both_agent_loops_clear_receipts_and_counters_on_retry() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    for streaming in [false, true] {
        let events = [
            StreamEvent::MeteredCost(Some(123)),
            StreamEvent::InputIncludesCache(false),
            StreamEvent::CacheWriteTtls(CacheWriteTtls {
                five_minutes: 1,
                one_hour: 2,
            }),
            token_report(Some(30), Some(40), Some(5), Some(3)),
            StreamEvent::RetryRollback { attempt: 1, max: 2 },
            token_report(Some(0), Some(0), None, None),
        ];
        let (stored, reports) = usage_round(streaming, events, &[]).await;
        let usage = stored.unwrap();
        assert!(!usage.partial);
        assert_eq!(usage.metered_cost_nanos, None);
        assert_eq!((usage.input_tokens, usage.output_tokens), (0, 0));
        assert_eq!(usage.cache_read_input_tokens, None);
        assert_eq!(usage.cache_creation_input_tokens, None);
        if streaming {
            assert_eq!(reports.len(), 2);
            assert_eq!(
                reports[0].pricing,
                Some(UsagePricingStatus::Metered { nanos: 123 })
            );
            assert_eq!(reports[1].pricing, None);
            assert_eq!(reports[1].ttls, None);
            assert_eq!((reports[1].input, reports[1].output), (0, 0));
        }
    }
}

#[tokio::test]
async fn live_api_cost_clears_silent_retry_and_corrects_late_ttls() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let ttls = CacheWriteTtls {
        five_minutes: 1,
        one_hour: 2,
    };
    let initial = || {
        [
            StreamEvent::MeteredCost(Some(8)),
            StreamEvent::InputIncludesCache(false),
            token_report(Some(10), Some(2), Some(4), Some(3)),
        ]
    };
    let (stored, reports) = usage_round(
        true,
        initial()
            .into_iter()
            .chain([StreamEvent::RetryRollback { attempt: 2, max: 2 }]),
        &[],
    )
    .await;
    assert!(stored.is_none());
    assert_eq!(reports.len(), 2);
    assert_eq!(
        reports[0].pricing,
        Some(UsagePricingStatus::Metered { nanos: 8 })
    );
    assert_eq!(reports[1].pricing, Some(UsagePricingStatus::Partial));
    assert_eq!(reports[1].prompt_tokens, None);
    let (_, reports) = usage_round(
        true,
        initial()
            .into_iter()
            .chain([StreamEvent::CacheWriteTtls(ttls)]),
        &[],
    )
    .await;
    assert_eq!(reports.len(), 2);
    assert_eq!(reports[0].pricing, reports[1].pricing);
    assert_eq!(reports[1].ttls, Some(ttls));
}

#[tokio::test]
async fn live_api_cost_forwards_output_before_prompt_or_stream_end() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    for late_prompt in [false, true] {
        let (mut agent, provider_tx, _) = setup().await;
        let (tx, mut rx) = tokio_mpsc::unbounded_channel();
        let task = tokio::spawn(async move { agent.run_turn_streaming_mpsc(tx).await });
        let mut reports = vec![(None, Some(100), (0, 100)), (None, Some(200), (0, 200))];
        if late_prompt {
            reports.push((Some(500), None, (500, 200)));
        }
        for (input_tokens, output_tokens, expected) in reports {
            let pricing = if input_tokens.is_some() {
                // The receipt arrived after output, but the late prompt is
                // itself a new snapshot and must not need a final correction.
                provider_tx
                    .send(Ok(StreamEvent::MeteredCost(Some(17))))
                    .await
                    .unwrap();
                UsagePricingStatus::Metered { nanos: 17 }
            } else {
                UsagePricingStatus::Partial
            };
            provider_tx
                .send(Ok(token_report(input_tokens, output_tokens, None, None)))
                .await
                .unwrap();
            // Do not release any more output until the client sees this report.
            let got = tokio::time::timeout(Duration::from_secs(5), async {
                loop {
                    if let ServerEvent::TokenUsage {
                        input,
                        output,
                        pricing,
                        ..
                    } = rx.recv().await.expect("turn remains open")
                    {
                        break ((input, output), pricing);
                    }
                }
            })
            .await
            .expect("usage must arrive during inference");
            assert_eq!(got, (expected, Some(pricing)));
        }
        provider_tx
            .send(Ok(StreamEvent::TextDelta("done".into())))
            .await
            .unwrap();
        provider_tx
            .send(Ok(StreamEvent::MessageEnd {
                stop_reason: Some("end_turn".into()),
            }))
            .await
            .unwrap();
        drop(provider_tx);
        task.await.unwrap().unwrap();
        while let Ok(event) = rx.try_recv() {
            assert!(
                !matches!(event, ServerEvent::TokenUsage { .. }),
                "duplicate final usage"
            );
        }
    }
}

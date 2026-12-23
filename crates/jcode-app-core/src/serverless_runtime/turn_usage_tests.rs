// Purpose: Verify serving receipts and prices through retries, cache writes and missing usage.
// Invariants: Exclude rolled-back attempts from serving evidence and distinguish missing usage from zero.
// Outbound module/file tree:
// crates/jcode-app-core/src/serverless_runtime/turn_usage_tests.rs
// ├── crates/jcode-app-core/src/serverless_runtime/native_transport.rs
// ├── crates/jcode-app-core/src/serverless_runtime/turn_usage.rs
// ├── crates/jcode-base/src/message.rs
// ├── external: futures [test]
// ├── external: serde_json [test]
// └── external: tokio [test]
use super::*;
fn usage(i: Option<u64>, o: Option<u64>, read: Option<u64>) -> StreamEvent {
    StreamEvent::TokenUsage {
        input_tokens: i,
        output_tokens: o,
        cache_read_input_tokens: read,
        cache_creation_input_tokens: None,
    }
}
async fn request(model: &str, events: Vec<StreamEvent>) {
    let stream = observe(
        model,
        None,
        Accepted {
            model: model.to_owned(),
            stream: Box::pin(futures::stream::iter(events.into_iter().map(Ok))),
        },
    );
    tokio::spawn(stream.collect::<Vec<_>>()).await.unwrap();
}

#[tokio::test]
async fn serving_receipt_uses_only_the_coordinators_accepted_retry() {
    for (resolved, payload, expected) in [
        (None, true, "gpt-default"),
        (Some("not a model"), true, "gpt-default"),
        (Some("gpt-response"), true, "gpt-response"),
        (Some("failed-setup"), false, ""),
    ] {
        let (_, totals, account) = capture("openai", "route-alias", async {
            let route = VaultAccountRoute {
                account_key: "openai-api".into(),
                ..Default::default()
            };
            let mut events = vec![
                StreamEvent::TextDelta("rolled back".into()),
                StreamEvent::RetryRollback { attempt: 2, max: 2 },
            ];
            if let Some(model) = resolved {
                events.push(StreamEvent::ResolvedModel {
                    model: model.into(),
                });
            }
            if payload {
                events.push(StreamEvent::TextDelta("answer".into()));
            } else {
                events.push(StreamEvent::Error {
                    message: "rejected".into(),
                    retry_after_secs: None,
                });
            }
            let accepted = Accepted {
                model: "gpt-rolled-back".into(),
                stream: Box::pin(futures::stream::iter(events.into_iter().map(Ok))),
            };
            let stream = observe("gpt-default", Some(&route), accepted);
            tokio::spawn(stream.collect::<Vec<_>>()).await.unwrap();
            // A newly spawned request does not inherit capture, even if
            // the provider fork shares its account health with the parent.
            tokio::spawn(request("worker-model", vec![usage(Some(7), Some(1), None)]))
                .await
                .unwrap();
        })
        .await;
        assert_eq!(totals.model, expected);
        assert_eq!(account.as_deref(), payload.then_some("openai-api"));
    }
}

#[tokio::test]
async fn no_native_attempt_has_no_receipt_and_worker_telemetry_is_unchanged() {
    let (_, native, account) = capture("openai", "requested", async {}).await;
    assert!(native.model.is_empty() && account.is_none());
    let (_, worker, _) = capture("worker", "worker-model", async {}).await;
    assert_eq!(worker.model, "worker-model");
}

#[tokio::test]
async fn prices_final_observations_per_request_and_reports_resolved_model() {
    let (_, totals, _) = capture("anthropic", "requested", async {
        request(
            "requested",
            vec![
                usage(Some(100), None, Some(20)),
                usage(None, Some(3), None),
                usage(None, Some(5), None),
                StreamEvent::ResolvedModel {
                    model: "claude-sonnet-4-5".into(),
                },
            ],
        )
        .await;
        request("claude-sonnet-4-5", vec![usage(Some(7), Some(1), None)]).await;
    })
    .await;
    assert_eq!(totals.model, "claude-sonnet-4-5");
    assert_eq!(
        (totals.input_tokens, totals.output_tokens),
        (Some(127), Some(6))
    );
    assert_eq!(totals.tokens, Some(133));
    assert_eq!(
        totals.response_usage,
        Some(ResponseUsage {
            input_tokens: Some(7),
            output_tokens: Some(1),
            input_includes_cache: Some(false),
            ..Default::default()
        })
    );
    assert!(
        serde_json::to_value(&totals)
            .unwrap()
            .get("response_usage")
            .is_none()
    );
    assert!((totals.api_cost_usd.unwrap() - 0.000417).abs() < 1e-12);
}

#[tokio::test]
async fn receipt_uses_raw_counters_not_live_context_estimate_or_rolled_back_attempt() {
    let model = "claude-sonnet-4-5";
    let (_, totals, _) = capture(
        "anthropic",
        model,
        request(
            model,
            vec![
                usage(Some(100), Some(5), Some(20)),
                StreamEvent::RetryRollback { attempt: 2, max: 2 },
                StreamEvent::TextDelta("large preview".repeat(32)),
                usage(Some(7), Some(1), Some(20)),
                usage(Some(0), Some(2), Some(3)),
                usage(Some(6), Some(1), Some(200)),
                StreamEvent::MessageEnd { stop_reason: None },
                usage(None, Some(2), Some(0)),
            ],
        ),
    )
    .await;
    assert_eq!(totals.tokens, Some(134));
    assert_eq!(
        totals.response_usage,
        Some(ResponseUsage {
            input_tokens: Some(7),
            output_tokens: Some(2),
            cache_read_input_tokens: Some(0),
            input_includes_cache: Some(false),
            ..Default::default()
        })
    );

    for (last, expected) in [
        (StreamEvent::TextDelta("no counts".into()), None),
        (
            usage(None, Some(0), None),
            Some(ResponseUsage {
                output_tokens: Some(0),
                input_includes_cache: Some(true),
                ..Default::default()
            }),
        ),
    ] {
        let (_, totals, _) = capture("openai", "gpt-4o-mini", async {
            request("gpt-4o-mini", vec![usage(Some(100), Some(7), Some(80))]).await;
            request("gpt-4o-mini", vec![last]).await;
        })
        .await;
        assert_eq!(totals.response_usage, expected);
        assert!(totals.tokens.is_none() && totals.api_cost_usd.is_none());
    }
}

#[tokio::test]
async fn invalid_prompt_has_no_complete_turn_total_or_price() {
    for (provider, model, input) in [
        ("anthropic", "claude-sonnet-4-5", u64::MAX),
        ("openai", "gpt-4o-mini", 1),
    ] {
        let (_, totals, _) = capture(
            provider,
            model,
            request(model, vec![usage(Some(input), Some(0), Some(2))]),
        )
        .await;
        assert_eq!(totals.response_usage.unwrap().input_tokens, Some(input));
        assert!(totals.input_tokens.is_none() && totals.tokens.is_none());
        assert_eq!(totals.api_cost_usd, None);
    }
}
#[tokio::test]
async fn actual_write_ttls_count_once_and_missing_breakdown_is_not_free() {
    for (five_minutes, known) in [(Some(10), true), (Some(3), false), (None, false)] {
        let (_, totals, _) = capture("anthropic", "alias", async {
            let mut events = Vec::new();
            if let Some(five_minutes) = five_minutes {
                events.push(StreamEvent::CacheWriteTtls(
                    crate::message::CacheWriteTtls {
                        five_minutes,
                        one_hour: 20,
                    },
                ));
            }
            events.push(StreamEvent::TokenUsage {
                input_tokens: Some(100),
                output_tokens: Some(5),
                cache_read_input_tokens: Some(20),
                cache_creation_input_tokens: Some(30),
            });
            request("claude-sonnet-4-5", events).await;
        })
        .await;
        assert_eq!(totals.tokens, Some(155));
        if known {
            assert!((totals.api_cost_usd.unwrap() - 0.0005385).abs() < 1e-12);
        } else {
            assert_eq!(totals.api_cost_usd, None);
        }
    }
}

#[tokio::test]
async fn accepted_model_and_granted_speed_are_priced_per_request() {
    let (_, totals, _) = capture("openai", "unpriced-alias", async {
        let events = vec![
            StreamEvent::ServiceTier {
                tier: "priority".into(),
                requested: None,
            },
            StreamEvent::TokenUsage {
                input_tokens: Some(272_001),
                output_tokens: Some(1_000),
                cache_read_input_tokens: Some(250_000),
                cache_creation_input_tokens: Some(20_000),
            },
        ];
        let _ = observe(
            "alias",
            None,
            Accepted {
                model: "gpt-6.3-astra".into(),
                stream: Box::pin(futures::stream::iter(events.into_iter().map(Ok))),
            },
        )
        .collect::<Vec<_>>()
        .await;
        request("gpt-6.3-astra", vec![usage(Some(100_000), Some(0), None)]).await;
    })
    .await;
    assert_eq!(totals.tokens, Some(373_001));
    assert!((totals.api_cost_usd.unwrap() - 2.184032).abs() < 1e-10);
}

#[tokio::test]
async fn missing_usage_is_not_free_and_openai_cache_is_not_double_counted() {
    let (_, known, _) = capture(
        "openai",
        "gpt-4o-mini",
        request("gpt-4o-mini", vec![usage(Some(20), Some(4), Some(16))]),
    )
    .await;
    assert_eq!(known.tokens, Some(24));
    let (_, partial, _) = capture(
        "openai",
        "gpt-4o-mini",
        request(
            "gpt-4o-mini",
            vec![
                usage(Some(20), None, None),
                StreamEvent::RetryRollback { attempt: 1, max: 2 },
                usage(Some(7), Some(1), None),
            ],
        ),
    )
    .await;
    assert_eq!(
        (partial.input_tokens, partial.output_tokens),
        (Some(27), None)
    );
    assert_eq!((partial.tokens, partial.api_cost_usd), (None, None));
}

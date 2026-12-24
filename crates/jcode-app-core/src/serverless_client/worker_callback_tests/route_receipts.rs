// Purpose: Test which model and usage receipts a delegated turn accepts.
// Invariants: A new root call never inherits or revives the route of an older one.
// Outbound module/file tree:
// crates/jcode-app-core/src/serverless_client/worker_callback_tests/route_receipts.rs
// ├── crates/jcode-app-core/src/serverless_client/live_relay.rs
// ├── crates/jcode-app-core/src/serverless_client/worker_callback_tests.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn worker_receipts_follow_only_the_current_root_and_survive_delayed_rollback() -> Result<()> {
    use jcode_provider_core::ServingAuth::ApiKey;
    use live_relay::RelayItem::Event;
    let local = local_provider("openai");
    let provider = bound_worker(&local);
    let route = || StreamEvent::ServingRoute {
        model: "gpt-5.4".into(),
        auth_method: ApiKey,
    };
    for receipts in [
        vec![],
        vec![Some(0)],
        vec![Some(17)],
        vec![None],
        vec![Some(1), Some(1)],
        vec![None, Some(2), Some(3)],
    ] {
        let (tx, rx) = mpsc::channel(8);
        let (mut stream, routes, measured) = live_relay::worker_stream(&provider, rx);
        let binding = Binding::new("bound", &local, routes);
        let stale = stage_call(
            &binding,
            true,
            [
                route(),
                usage(Some(100), Some(10), None, None),
                StreamEvent::MeteredCost(Some(88)),
                end(),
            ],
        )?;
        assert!(matches!(
            stream.next().await.unwrap()?,
            StreamEvent::ServingRoute { .. }
        ));
        let rollback = StreamEvent::RetryRollback { attempt: 1, max: 2 };
        let root = stage_call(
            &binding,
            true,
            [
                route(),
                StreamEvent::MeteredCost(Some(77)),
                rollback.clone(),
                route(),
                usage(Some(200), Some(20), None, None),
                end(),
            ]
            .into_iter()
            .chain(receipts.iter().copied().map(StreamEvent::MeteredCost)),
        )?;
        assert!(root.finish(|| true));
        assert!(stale.finish(|| true));
        assert!(
            stage_call(
                &binding,
                false,
                [
                    StreamEvent::MeteredCost(Some(44)),
                    usage(Some(9), Some(9), None, None),
                    end()
                ]
            )?
            .finish(|| true)
        );
        // The watch wins before a delayed gateway rollback. Finish also closes
        // the watch sender. Replaying the latest route must not require a wake.
        tx.try_send(Event(Ok(rollback))).unwrap();
        tx.try_send(Event(Ok(StreamEvent::MeteredCost(Some(999)))))
            .unwrap();
        let key = binding.0.clone();
        live_relay::finish(
            &tx,
            handoff::FinishedTurn {
                response: String::new(),
                served_account: Some("openai-api".into()),
                served_model: Some("gpt-stale".into()),
                response_usage: Some(ResponseUsage {
                    input_tokens: Some(999),
                    ..Default::default()
                }),
            },
            "worker",
            &Default::default(),
            Some((binding, measured)),
        )
        .await;
        drop(tx);
        assert!(bound_inference_provider(&key, "bound", true).is_err());
        assert!(matches!(
            stream.next().await.unwrap()?,
            StreamEvent::ServingRoute { .. }
        ));
        assert!(matches!(
            stream.next().await.unwrap()?,
            StreamEvent::RetryRollback { .. }
        ));
        assert_eq!(provider.serving_auth_method(), None);
        assert!(matches!(
            stream.next().await.unwrap()?,
            StreamEvent::ServingRoute { .. }
        ));
        for expected in receipts.into_iter().take(2) {
            assert!(
                matches!(stream.next().await.unwrap()?, StreamEvent::MeteredCost(value) if value == expected)
            );
        }
        assert!(matches!(
            stream.next().await.unwrap()?,
            StreamEvent::InputIncludesCache(true)
        ));
        assert!(matches!(
            stream.next().await.unwrap()?,
            StreamEvent::TokenUsage {
                input_tokens: Some(200),
                output_tokens: Some(20),
                ..
            }
        ));
        assert!(matches!(
            stream.next().await.unwrap()?,
            StreamEvent::MessageEnd { .. }
        ));
        assert!(stream.next().await.is_none());
        assert_eq!(provider.serving_model().as_deref(), Some("gpt-5.4"));
        assert_eq!(provider.serving_auth_method(), Some(ApiKey));
    }
    Ok(())
}

#[tokio::test]
async fn worker_new_model_less_root_cannot_inherit_or_revive_old_route() -> Result<()> {
    let local = local_provider("openai");
    let provider = bound_worker(&local);
    let (tx, rx) = mpsc::channel(3);
    let (mut stream, routes, measured) = live_relay::worker_stream(&provider, rx);
    let binding = Binding::new("bound", &local, routes);
    let previous = stage_call(
        &binding,
        true,
        [
            StreamEvent::ServingRoute {
                model: "gpt-old".into(),
                auth_method: jcode_provider_core::ServingAuth::ApiKey,
            },
            usage(Some(1), Some(2), None, None),
            StreamEvent::MeteredCost(Some(98)),
            end(),
        ],
    )?;
    assert!(matches!(
        stream.next().await.unwrap()?,
        StreamEvent::ServingRoute { .. }
    ));
    assert!(
        stage_call(
            &binding,
            true,
            [usage(Some(200), Some(20), None, None), end()]
        )?
        .finish(|| true)
    );
    previous.observe(local.as_ref())(&Ok(StreamEvent::ResolvedModel {
        model: "old-late".into(),
    }));
    assert!(previous.finish(|| true));
    live_relay::finish(
        &tx,
        handoff::FinishedTurn {
            response: String::new(),
            served_account: None,
            served_model: None,
            response_usage: None,
        },
        "worker",
        &Default::default(),
        Some((binding, measured)),
    )
    .await;
    drop(tx);
    assert!(matches!(
        stream.next().await.unwrap()?,
        StreamEvent::InputIncludesCache(true)
    ));
    assert_eq!(provider.serving_model(), None);
    assert_eq!(provider.serving_auth_method(), None);
    assert!(matches!(
        stream.next().await.unwrap()?,
        StreamEvent::TokenUsage {
            input_tokens: Some(200),
            output_tokens: Some(20),
            ..
        }
    ));
    assert!(matches!(
        stream.next().await.unwrap()?,
        StreamEvent::MessageEnd { .. }
    ));
    assert!(stream.next().await.is_none());
    Ok(())
}

#[tokio::test]
async fn delegated_model_requires_a_current_local_coordinator_observation() -> Result<()> {
    let local = local_provider("callback-test");
    let provider = bound_worker(&local);
    let (gateway, rx) = mpsc::channel(5);
    let (mut stream, models, _) = live_relay::worker_stream(&provider, rx);
    let binding = Binding::new("bound", &local, models);
    assert!(bound_inference_provider(&binding.0, "other", true).is_err());
    let (_, old) = bound_inference_provider(&binding.0, "bound", true)?;
    let (_, root) = bound_inference_provider(&binding.0, "bound", true)?;
    let (_, fork) = bound_inference_provider(&binding.0, "bound", false)?;
    let old = old.observe(local.as_ref());
    let root = root.observe(local.as_ref());
    let fork = fork.observe(local.as_ref());
    let model = |id: &str| Ok(StreamEvent::ResolvedModel { model: id.into() });
    root(&model("sdk-real"));
    old(&model("superseded"));
    fork(&model("child"));
    root(&model("https://invalid"));
    drop(binding);
    root(&model("expired"));
    for event in live_relay::identity_events(Some("openai:fake".into()), Some("gpt-fake".into()))
        .chain([
            StreamEvent::InputIncludesCache(true),
            usage(Some(99), Some(88), None, None),
            StreamEvent::MeteredCost(Some(123)),
        ])
    {
        gateway
            .try_send(live_relay::RelayItem::Event(Ok(event)))
            .unwrap();
    }
    drop(gateway);
    assert_eq!(provider.serving_model(), None);
    assert!(
        matches!(stream.next().await.unwrap()?, StreamEvent::ResolvedModel { model } if model == "sdk-real")
    );
    assert!(stream.next().await.is_none());
    assert_eq!(provider.serving_model().as_deref(), Some("sdk-real"));
    assert_eq!(provider.serving_account_key(), None);

    let (mut stale, late, _) = live_relay::worker_stream(&provider, mpsc::channel(1).1);
    late.send(WorkerRoute {
        resolved: Some("previous-call".into()),
        ..Default::default()
    })
    .unwrap();
    let (mut current, local, _) = live_relay::worker_stream(&provider, mpsc::channel(1).1);
    assert!(stale.next().await.is_none());
    local
        .send(WorkerRoute {
            resolved: Some("previous-workspace".into()),
            ..Default::default()
        })
        .unwrap();
    provider.set_working_dir(std::path::Path::new("elsewhere"));
    assert!(current.next().await.is_none());
    assert_eq!(provider.serving_model(), None);
    Ok(())
}

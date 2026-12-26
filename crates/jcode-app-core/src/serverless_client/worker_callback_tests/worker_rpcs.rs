// Purpose: Test settlement and tool result delivery over real worker connections.
// Invariants: Two calls settle once and a duplicate callback is rejected.
// Outbound module/file tree:
// crates/jcode-app-core/src/serverless_client/worker_callback_tests/worker_rpcs.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/serverless_client/worker_callback_tests.rs
// ├── crates/jcode-app-core/src/serverless_runtime.rs
// ├── crates/jcode-app-core/src/tool/remote_exec.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-serverless/src/auth_proxy.rs
// ├── crates/jcode-serverless/src/lib.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: futures [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;
use jcode_serverless::{SecretString, TenantId, auth_proxy::TenantGrantSigner};

#[tokio::test]
async fn two_worker_rpcs_settle_once_at_provider_and_mirror_only_final_receipt() -> Result<()> {
    use crate::provider_activity::{self, UsageDestination};
    use crate::{
        agent::Agent,
        message::Role,
        protocol::{ServerEvent, UsagePricingStatus},
        tool::Registry,
    };
    const SOURCE: &str = "openai:api-key";
    const MODEL: &str = "gpt-5.4";

    #[derive(Clone, Default)]
    struct TwoRounds(Arc<AtomicUsize>);
    #[async_trait::async_trait]
    impl Provider for TwoRounds {
        fn name(&self) -> &str {
            "openai"
        }
        fn model(&self) -> String {
            MODEL.into()
        }
        fn fork(&self) -> Arc<dyn Provider> {
            Arc::new(self.clone())
        }
        async fn complete(
            &self,
            _: &[Message],
            _: &[ToolDefinition],
            _: &str,
            _: Option<&str>,
        ) -> Result<EventStream> {
            let round = self.0.fetch_add(1, Ordering::SeqCst);
            anyhow::ensure!(round <= 1, "unexpected provider call");
            let input = Some(if round == 0 { 100 } else { 200 });
            let output = Some(if round == 0 { 10 } else { 20 });
            let mut events = if round == 0 {
                vec![
                    StreamEvent::ServingRoute {
                        model: "gpt-first".into(),
                        auth_method: jcode_provider_core::ServingAuth::ApiKey,
                    },
                    StreamEvent::ToolUseStart {
                        id: "tool-1".into(),
                        name: "read".into(),
                    },
                    StreamEvent::ToolInputDelta(r#"{"file_path":"probe.txt"}"#.into()),
                    StreamEvent::ToolUseEnd,
                ]
            } else {
                vec![StreamEvent::TextDelta("read complete".into())]
            };
            // Use the actual provider-owned write, including a late receipt.
            let receipt = UsageDestination::ApiKey(SOURCE.into())
                .record(
                    MODEL,
                    None,
                    provider_activity::ResponseUsage {
                        input,
                        output,
                        ..Default::default()
                    },
                )
                .await
                .context("missing provider receipt")?;
            events.extend([
                usage(input, output, None, None),
                StreamEvent::MessageEnd {
                    stop_reason: Some(if round == 0 { "tool_use" } else { "end_turn" }.into()),
                },
                receipt,
            ]);
            Ok(Box::pin(futures::stream::iter(events.into_iter().map(Ok))))
        }
    }

    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new()?;
    let storage = tempfile::tempdir()?;
    let directory = tempfile::tempdir()?;
    std::fs::write(directory.path().join("probe.txt"), "ok")?;
    let signer = TenantGrantSigner::new(SecretString::new("worker-usage-test-signing-key"));
    let tenant = TenantId::remote("worker-usage-test")?;
    let grant = signer.issue(&tenant, "worker", 600);
    let gateway = crate::serverless_runtime::start_agent_gateway(
        "127.0.0.1:0".parse()?,
        storage.path().to_owned(),
        "http://127.0.0.1:1".into(),
        signer,
        Arc::new(|_, _| anyhow::bail!("unexpected hosted inference")),
    )
    .await?;
    let local = TwoRounds::default();
    let provider = Arc::new(ServerlessGatewayProvider {
        inference: Some(Arc::new(local.clone())),
        gateway_url: format!("http://{}", gateway.addr()),
        grant: grant.expose().to_owned(),
        grant_lifecycle: None,
        selection: Mutex::new(exact_route::Selection::new("worker".into())),
        execution: exec_worker::ExecutionWorker::new(directory.path().to_owned()),
        serving: Default::default(),
        interrupts: Default::default(),
    });
    let mut agent = Agent::new(provider.clone(), Registry::empty());
    agent.add_message(Role::User, Message::user("read probe.txt").content);
    let session = agent.session_id().to_owned();
    let lease = agent.claim_server_turn()?;
    let (tx, mut rx) = mpsc::unbounded_channel();
    tokio::time::timeout(
        Duration::from_secs(180),
        agent.continue_turn_after_failover(&lease, None, tx),
    )
    .await??;
    assert_eq!(local.0.load(Ordering::SeqCst), 2);
    let mut reports = Vec::new();
    while let Ok(event) = rx.try_recv() {
        if let ServerEvent::TokenUsage {
            response_only,
            input,
            output,
            pricing,
            ..
        } = event
        {
            reports.push((response_only, input, output, pricing));
        }
    }
    assert_eq!(
        reports,
        [(
            true,
            200,
            20,
            Some(UsagePricingStatus::Metered { nanos: 800_000 })
        )]
    );
    let stored = crate::session::Session::load(&session)?;
    let receipt = stored
        .messages
        .last()
        .and_then(|m| m.token_usage.as_ref())
        .context("missing local receipt")?;
    assert!(receipt.response_only && !receipt.partial);
    assert_eq!(receipt.response_cost_nanos(), Some(800_000));
    let totals = stored.token_usage_totals();
    assert!(totals.partial);
    assert_eq!(totals.complete_cost_nanos(), None);
    assert_eq!(totals.prompt_tokens(), None);
    assert_eq!(totals.observed_prompt_tokens(), Some(200));
    assert!(
        agent
            .get_history()
            .iter()
            .all(|row| row.response_stats.is_none())
    );
    assert_eq!(provider.serving_model(), None);
    assert_eq!(provider.serving_auth_method(), None);
    let spend = provider_activity::spend_snapshot(SOURCE).context("missing provider ledger")?;
    assert!((spend.all_time_usd - 0.0012).abs() < 1e-12, "{spend:?}");
    assert_eq!(spend.all_time_unpriced_requests, 0);
    assert!(provider_activity::spend_snapshot("serverless").is_none());
    crate::tool::remote_exec::unregister_session_worker(
        &crate::serverless_runtime::scoped_session_id(&tenant, &session),
    )
    .await;
    Ok(())
}

#[tokio::test]
async fn reverse_worker_delivers_both_result_kinds_and_rejects_duplicate_callbacks() -> Result<()> {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new()?;
    let storage = tempfile::tempdir()?;
    let signer = TenantGrantSigner::new(SecretString::new("callback-test-signing-key"));
    let tenant = TenantId::remote("callback-test")?;
    let grant = signer.issue(&tenant, "worker", 600);
    let gateway = crate::serverless_runtime::start_agent_gateway(
        "127.0.0.1:0".parse()?,
        storage.path().to_owned(),
        "http://127.0.0.1:1".into(),
        signer,
        Arc::new(|_, _| anyhow::bail!("a worker inference cannot use a host provider")),
    )
    .await?;
    for duplicate in [false, true] {
        let directory = tempfile::tempdir()?;
        let session = format!("callback-{duplicate}");
        let (sender, rx) = mpsc::channel(1);
        let calls = Arc::new(AtomicUsize::new(0));
        let sdk = Sdk {
            transport: "openai",
            sender,
            replies: Arc::new(Mutex::new(Some(rx))),
            calls: calls.clone(),
            duplicate,
        };
        let provider = ServerlessGatewayProvider {
            inference: Some(Arc::new(sdk)),
            gateway_url: format!("http://{}", gateway.addr()),
            grant: grant.expose().to_owned(),
            grant_lifecycle: None,
            selection: Mutex::new(exact_route::Selection::new("worker".into())),
            execution: exec_worker::ExecutionWorker::new(directory.path().to_owned()),
            serving: Default::default(),
            interrupts: Default::default(),
        };
        provider.set_session_id(&session);
        assert_eq!(provider.serving_provider().as_deref(), Some("SDK profile"));
        assert_eq!(provider.serving_model(), None);
        assert_eq!(provider.model(), "sdk-test");
        let mut observed = Vec::new();
        let mut measurements = Vec::new();
        let mut upstream = None;
        let result = tokio::time::timeout(Duration::from_secs(180), async {
            let mut stream = provider
                .complete(&[Message::user("write once")], &[], "", None)
                .await?;
            let mut text = String::new();
            while let Some(event) = stream.next().await {
                match event? {
                    StreamEvent::UpstreamProvider { provider } => upstream = Some(provider),
                    StreamEvent::ResolvedModel { model } => {
                        assert_eq!(provider.serving_model().as_ref(), Some(&model));
                        assert_eq!(
                            provider.serving_auth_method(),
                            Some(jcode_provider_core::ServingAuth::ApiKey)
                        );
                        observed.push(model);
                    }
                    StreamEvent::TextDelta(delta) => text.push_str(&delta),
                    StreamEvent::InputIncludesCache(inclusive) => {
                        assert!(inclusive);
                        measurements.push("layout");
                    }
                    StreamEvent::TokenUsage {
                        input_tokens,
                        output_tokens,
                        cache_read_input_tokens,
                        cache_creation_input_tokens,
                    } => {
                        assert_eq!((input_tokens, output_tokens), (Some(15), Some(2)));
                        assert_eq!(
                            (cache_read_input_tokens, cache_creation_input_tokens),
                            (Some(4), Some(0))
                        );
                        measurements.push("usage");
                    }
                    StreamEvent::MeteredCost(nanos) => {
                        assert_eq!(nanos, Some(123));
                        assert!(serde_json::to_vec(&StreamEvent::MeteredCost(nanos)).is_err());
                        measurements.push("local receipt");
                    }
                    StreamEvent::MessageEnd { .. } => measurements.push("end"),
                    StreamEvent::Error { message, .. } => anyhow::bail!(message),
                    StreamEvent::NativeToolCall { .. } => {
                        anyhow::bail!("callback leaked to the client loop")
                    }
                    _ => {}
                }
            }
            Ok::<_, anyhow::Error>(text)
        })
        .await?;
        if duplicate {
            assert!(measurements.is_empty(), "{measurements:?}");
            let error = format!("{:#}", result.unwrap_err());
            assert!(
                crate::network_retry::hosted_turn_stop(&error).is_some(),
                "{error}"
            );
        } else {
            assert_eq!(result?, "both receipts verified");
            assert_eq!(measurements, ["local receipt", "layout", "usage", "end"]);
            assert_eq!(observed, ["sdk-actual"]);
            assert_eq!(upstream.as_deref(), Some("Compute"));
            assert_eq!(provider.fork().serving_auth_method(), None);
            assert_eq!(provider.serving_model().as_deref(), Some("sdk-actual"));
            assert_eq!(provider.model(), "sdk-test");
            assert_eq!(provider.fork().serving_model(), None);
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(
            std::fs::read_to_string(directory.path().join("callback.txt"))?,
            "first"
        );
        drop(provider);
        crate::tool::remote_exec::unregister_session_worker(
            &crate::serverless_runtime::scoped_session_id(&tenant, &session),
        )
        .await;
    }
    Ok(())
}

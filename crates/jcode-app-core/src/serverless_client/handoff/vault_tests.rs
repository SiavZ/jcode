// Purpose: Simulate a missing route or expired grant during a live turn.
// Invariants: Bind repair to the selected account and keep the original turn in flight.
// Outbound module/file tree:
// crates/jcode-app-core/src/serverless_client/handoff/vault_tests.rs
// ├── crates/jcode-app-core/src/serverless_client.rs
// ├── crates/jcode-app-core/src/serverless_client/conversation.rs
// ├── crates/jcode-app-core/src/serverless_client/credential_lifecycle.rs
// ├── crates/jcode-app-core/src/serverless_client/exact_route.rs
// ├── crates/jcode-app-core/src/serverless_client/exec_worker.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-serverless/src/auth_proxy.rs
// ├── crates/jcode-serverless/src/gateway.rs
// ├── crates/jcode-serverless/src/lib.rs
// ├── external: anyhow [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn live_worker_can_repair_its_own_missing_route_without_reposting() -> Result<()> {
    live_vault_repair(false).await
}

#[tokio::test]
async fn live_relay_can_renew_before_inference_without_reposting() -> Result<()> {
    live_vault_repair(true).await
}

async fn live_vault_repair(renewal: bool) -> Result<()> {
    use jcode_serverless::auth_proxy::{AuthProxyServer, TenantGrantSigner, TenantSecretVault};
    use jcode_serverless::gateway::{
        GatewayHandlers, LiveVaultSync, ServerlessGateway, TurnResult,
    };
    use jcode_serverless::{SecretString, TenantId};
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    let sandbox = crate::auth::test_sandbox::AuthTestSandbox::new()?;
    let _token = jcode_env::EnvVarGuard::set("JCODE_API_KEY", "test-account-only");
    let label = crate::auth::codex::upsert_account_from_tokens(
        &crate::auth::codex::primary_account_label(),
        "fixture-oauth",
        "fixture-refresh",
        None,
        Some(9_999_999_999_999),
    )?;
    let key = format!("openai:{label}");
    let _keys = jcode_env::EnvVarGuard::set(SERVERLESS_VAULT_KEYS_ENV, &key);
    let signer = TenantGrantSigner::new(SecretString::new("sync-test"));
    let tenant = TenantId::remote("sync-tenant")?;
    let vault = TenantSecretVault::new();
    let proxy = AuthProxyServer::start(
        "127.0.0.1:0".parse()?,
        "127.0.0.1:1".parse()?,
        signer.clone(),
        vault.clone(),
    )
    .await?;
    let grant = signer.issue(&tenant, "openai", 600);
    let root = tempfile::tempdir()?;
    let calls = Arc::new(AtomicUsize::new(0));
    let attempts = calls.clone();
    let observed = vault.clone();
    let expected = key.clone();
    let gateway = ServerlessGateway::start_with_handlers(
        "127.0.0.1:0".parse()?,
        root.path().into(),
        format!("http://{}", proxy.addr()),
        signer,
        GatewayHandlers {
            account_verifier: Some(Arc::new(|token| {
                Box::pin(async move {
                    anyhow::ensure!(token == "test-account-only", "invalid token");
                    TenantId::remote("sync-tenant")
                })
            })),
            worker_attach: Some(Arc::new(|_, _, mut socket, _, _, _| {
                Box::pin(async move {
                    let _ = socket.read_u8().await;
                })
            })),
            turn_executor: Some(Arc::new(move |ctx, _, req| {
                let observed = observed.clone();
                let expected = expected.clone();
                assert_eq!(attempts.fetch_add(1, Ordering::SeqCst), 0);
                Box::pin(async move {
                    // A scheduled worker may start before the first text/tool event.
                    let signal = LiveVaultSync::capture();
                    assert!(!signal.request());
                    if renewal {
                        assert!(signal.request_renewal(&expected));
                        assert!(!signal.request_renewal(&expected));
                    } else {
                        tokio::spawn(async move {
                            signal.worker_dispatched();
                            assert!(signal.request());
                            assert!(signal.request());
                        })
                        .await?;
                    }
                    let owner = ctx.tenant_id().as_key();
                    while observed.routing_snapshot(owner)["routing_revision"] == 0 {
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    }
                    assert_eq!(
                        observed.routing_snapshot(owner)["routing"]["routes"][0]["account_key"],
                        expected
                    );
                    Ok(TurnResult {
                        response: "continued".into(),
                        served_account: Some(expected),
                        context: req.context,
                        usage: None,
                    })
                })
            })),
            ..Default::default()
        },
    )
    .await?;
    let provider = ServerlessGatewayProvider {
        inference: None,
        gateway_url: format!("http://{}", gateway.addr()),
        grant: grant.expose().into(),
        grant_lifecycle: None,
        selection: std::sync::Mutex::new(exact_route::Selection::new("openai".into())),
        serving: Default::default(),
        interrupts: Default::default(),
        execution: exec_worker::ExecutionWorker::new(sandbox.root().to_owned()),
    };
    provider.set_session_id("repair-test");
    provider.set_model(&format!("openai-oauth@{label}:gpt-future-2077"))?;
    let (_, context) = conversation::prepare_turn(&[Message::user("one turn")], "")?;
    let wrong = reupload_local_vault(
        &provider.gateway_url,
        "openai",
        Some((&context, "other:openai:0.sig")),
    )
    .await
    .unwrap_err();
    assert!(wrong.to_string().contains("account changed"));
    assert_eq!(
        vault.routing_snapshot(tenant.as_key())["routing_revision"],
        0
    );
    tokio::time::timeout(Duration::from_secs(180), async {
        let mut stream = provider
            .complete(&[Message::user("one turn")], &[], "", None)
            .await?;
        let mut reply = String::new();
        while let Some(event) = stream.next().await {
            if let StreamEvent::TextDelta(text) = event? {
                reply.push_str(&text);
            }
        }
        assert_eq!(reply, "continued");
        Ok::<_, anyhow::Error>(())
    })
    .await??;
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        vault.routing_snapshot(tenant.as_key())["routing_revision"],
        1
    );
    assert_eq!(provider.serving_account_key().as_ref(), Some(&key));
    Ok(())
}

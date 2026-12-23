// Purpose: Exercise exact account restoration, unavailable pins, compaction and forks.
// Invariants: Never fetch an unrelated primary when a saved credential cannot be resolved.
// Outbound module/file tree:
// crates/jcode-app-core/src/serverless_runtime/route_restore_tests.rs
// ├── crates/jcode-app-core/src/serverless_runtime.rs
// ├── crates/jcode-app-core/src/serverless_runtime_part_01_tests.rs
// ├── crates/jcode-app-core/src/serverless_runtime_tests.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── external: anyhow [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn byok_exact_route_unpinned_restore_uses_api_only_primary() -> Result<()> {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new()?;
    for (name, header, response) in [
        (
            "anthropic",
            "x-jcode-provider: anthropic\r\n",
            r#"{"content":[],"stop_reason":"end_turn"}"#.to_owned(),
        ),
        (
            "openai",
            "x-jcode-provider: openai\r\n",
            responses_sse("ok"),
        ),
    ] {
        let key = format!("{name}-api");
        let snapshot = serde_json::json!({
            "routing_revision": 1,
            "routing": {"version": 1, "failover_enabled": false, "routes": [{
                "provider": name, "slot": name, "account_key": key,
                "priority": 1, "auto_switch": false
            }]}
        });
        let (provider, server) = native_mock(
            name,
            vec![
                ("get /v1/vault/routing ", 200, snapshot.to_string()),
                (header, 200, credential(PRIMARY_SECRET)),
                (PRIMARY_SECRET, 200, response),
            ],
            None,
        )
        .await;
        // Mirror the gateway's session for a turn with no client route. Attaching
        // the agent re-applies this model with a provider-only prefix.
        let provider = Arc::new(provider);
        let model = provider.model();
        let mut session = Session::create(None, None);
        session.use_external_store();
        session.model = Some(model.clone());
        session.provider_key = Some(name.into());
        session.route_api_method = None;
        let registry = serverless_registry(provider.clone()).await;
        let _agent = Agent::new_with_session(provider.clone(), registry, session, None);
        assert_eq!(provider.model(), model);
        let _stream = provider.complete(&[], &[], "", None).await?;
        assert_eq!(provider.serving_account_key(), Some(key));
        server.await?;
    }
    Ok(())
}

#[tokio::test]
async fn byok_exact_route_restore_preserves_model_and_saved_pins() -> Result<()> {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new()?;
    let (provider, server) = byok_mock(vec![]).await;
    let model = "claude-future-2099";
    for (method, oauth, label) in [
        (None, None, None),
        (Some("anthropic-api-key"), Some(false), None),
        (Some("claude-oauth"), Some(true), None),
        (Some("claude-oauth@Personal"), Some(true), Some("Personal")),
    ] {
        let restored = crate::provider::restore_session_model(
            &provider,
            model,
            Some("anthropic"),
            method,
            false,
        )?;
        assert!(restored.healed_route.is_none());
        assert!(provider.set_model("openai:other").is_err());
        let route = provider.exact_route.lock().unwrap();
        let route = route.as_ref().unwrap();
        assert_eq!(route.model, model);
        assert_eq!(route.oauth, oauth);
        assert_eq!(route.label.as_deref(), label);
    }
    server.await?;
    Ok(())
}

#[tokio::test]
async fn byok_exact_route_resolves_fresh_manual_slot_without_failover() {
    let mut snapshot: serde_json::Value = serde_json::from_str(&routing_response()).unwrap();
    snapshot["routing"]["failover_enabled"] = false.into();
    snapshot["routing"]["routes"][1]["auto_switch"] = false.into();
    snapshot["routing"]["routes"][1]["slot"] = "anthropic#7".into();
    let secret = "sk-ant-oat-exact-account";
    let (provider, server) = byok_mock(vec![
        ("get /v1/vault/routing ", 200, snapshot.to_string()),
        ("x-jcode-provider: anthropic#7\r\n", 200, credential(secret)),
        (
            "sk-ant-oat-exact-account|model|claude-future-exact-2077",
            429,
            "rate limited".into(),
        ),
        ("get /v1/vault/routing ", 200, snapshot.to_string()),
    ])
    .await;
    provider
        .set_model("claude-oauth@b:claude-future-exact-2077")
        .unwrap();
    assert_eq!(provider.model(), "claude-future-exact-2077");
    assert_eq!(provider.oauth_account_label().as_deref(), Some("b"));
    let error = provider.complete(&[], &[], "", None).await.err().unwrap();
    assert!(error.to_string().contains("429"));
    let fork = provider.fork();
    let error = fork.complete(&[], &[], "", None).await.err().unwrap();
    assert!(
        error
            .to_string()
            .contains("selected serverless account is cooling down")
    );
    server.await.unwrap();
}

#[tokio::test]
async fn byok_exact_route_missing_account_and_legacy_proxy_never_fetch_primary() {
    for (status, snapshot) in [(200, routing_response()), (404, "{}".into())] {
        let (provider, server) =
            byok_mock(vec![("get /v1/vault/routing ", status, snapshot)]).await;
        provider
            .set_model("claude-oauth@missing:claude-future-2077")
            .unwrap();
        assert!(provider.complete(&[], &[], "", None).await.is_err());
        server.await.unwrap();
    }
}

#[tokio::test]
async fn byok_gateway_compacts_both_native_providers() {
    for (provider, server) in [byok_mock(vec![]).await, openai_mock(vec![]).await] {
        assert!(provider.supports_compaction());
        assert!(provider.uses_jcode_compaction());
        server.await.unwrap();
    }
}

#[tokio::test]
async fn byok_exact_route_forks_own_model_and_account_state() {
    let (provider, server) = byok_mock(vec![]).await;
    provider
        .set_model("claude-oauth@a:claude-original-2077")
        .unwrap();
    let fork = provider.fork();
    fork.set_model("claude-oauth@b:claude-fork-2077").unwrap();
    assert_eq!(provider.model(), "claude-original-2077");
    assert_eq!(provider.oauth_account_label().as_deref(), Some("a"));
    assert_eq!(fork.model(), "claude-fork-2077");
    assert_eq!(fork.oauth_account_label().as_deref(), Some("b"));
    server.await.unwrap();
}

// Purpose: Check manifest authority, legacy OAuth inference and persistent effort routing.
// Invariants: Reject opaque credentials without an identity and preserve the chosen authentication mode.
// Outbound module/file tree:
// crates/jcode-app-core/src/serverless_runtime/identity_tests.rs
// ├── crates/jcode-app-core/src/serverless_runtime_tests.rs
// ├── crates/jcode-serverless/src/gateway/vault_routes.rs
// ├── external: anyhow [test]
// ├── external: base64 [test]
// ├── external: futures [test]
// ├── external: serde_json [test]
// └── external: tokio [test]
use super::*;

#[test]
fn byok_manifest_auth_identity_is_authoritative() {
    assert!(account_oauth_mode("openai", "openai:legacy-account").unwrap());
    assert!(account_oauth_mode("anthropic", "claude:legacy-account").unwrap());
    assert!(!account_oauth_mode("openai", "openai-api").unwrap());
    assert!(!account_oauth_mode("anthropic", "anthropic-api").unwrap());
    assert!(account_oauth_mode("openai", "claude:wrong-provider").is_err());
    assert!(!initial_auth_rejection(&anyhow::anyhow!(
        "provider failed model1401"
    )));
}

#[tokio::test]
async fn byok_openai_legacy_jwt_infers_account_and_opaque_snapshot_fails_closed() {
    use base64::Engine;
    let claims = serde_json::json!({"https://api.openai.com/auth":{"chatgpt_account_id":"tenant-jwt-account"}});
    let jwt = format!(
        "header.{}.signature",
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(claims.to_string())
    );
    let (provider, server) = openai_mock(vec![
        ("x-jcode-provider: openai\r\n", 200, credential(&jwt)),
        (
            "x-jcode-provider: openai\r\n",
            200,
            credential("opaque-ambiguous-token"),
        ),
    ])
    .await;
    let snapshot = provider.fetch_secret_slot("openai", Some(1)).await.unwrap();
    assert!(snapshot.oauth);
    assert_eq!(snapshot.account_id.as_deref(), Some("tenant-jwt-account"));
    let error = provider
        .fetch_secret_slot("openai", Some(1))
        .await
        .err()
        .unwrap();
    assert!(error.to_string().contains("routing metadata"));
    assert!(!error.to_string().contains("opaque-ambiguous-token"));
    server.await.unwrap();
}

#[tokio::test]
async fn byok_astra_oauth_persistent_uses_codex_effort() {
    use futures::StreamExt;
    let (provider, server) = openai_mock(vec![
        ("get /v1/vault/routing ", 200, openai_routing_response()),
        (
            "x-jcode-provider: openai\r\n",
            200,
            credential(PRIMARY_SECRET),
        ),
        (
            "sk-primary-regression-secret|model|gpt-6.3-astra|effort|disabled",
            200,
            responses_sse("ok"),
        ),
    ])
    .await;
    provider.set_model("openai-oauth@a:gpt-6.1-sol").unwrap();
    assert!(provider.set_reasoning_effort("persistent").is_err());
    provider.set_model("openai-oauth@a:gpt-6.3-astra").unwrap();
    // The tenant transport must select Persistent without a client override.
    let stream = provider.complete(&[], &[], "", None).await.unwrap();
    let events: Vec<_> = stream.collect().await;
    server.await.unwrap();
    assert!(
        events
            .iter()
            .any(|event| matches!(event, Ok(StreamEvent::TextDelta(text)) if text == "ok"))
    );
}

#[tokio::test]
async fn byok_astra_api_persistent_retries_at_max_on_clock_rejection() {
    use futures::StreamExt;
    let mut routing: serde_json::Value = serde_json::from_str(&openai_routing_response()).unwrap();
    routing["routing"]["routes"][0]["account_key"] = "openai-api".into();
    let (provider, server) = openai_mock(vec![
        ("get /v1/vault/routing ", 200, routing.to_string()),
        (
            "x-jcode-provider: openai\r\n",
            200,
            credential(PRIMARY_SECRET),
        ),
        (
            "sk-primary-regression-secret|model|gpt-6.3-astra|effort|persistent",
            400,
            r#"{"detail":"Unsupported tool type: clock"}"#.into(),
        ),
        (
            "sk-primary-regression-secret|model|gpt-6.3-astra|effort|max",
            200,
            responses_sse("ok"),
        ),
    ])
    .await;
    provider.set_model("openai-api-key:gpt-6.3-astra").unwrap();
    let events: Vec<_> = provider
        .complete(&[], &[], "", None)
        .await
        .unwrap()
        .collect()
        .await;
    server.await.unwrap();
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Ok(StreamEvent::TextDelta(text)) if text == "ok"))
    );
}

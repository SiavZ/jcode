// Purpose: Preserve the serverless runtime tests implementation in bounded source parts.

#[tokio::test]
async fn byok_legacy_manual_disabled_and_unknown_versions_never_guess_alternates() {
    for policy in [
        "legacy",
        "manual-source",
        "manual-target",
        "disabled",
        "version",
    ] {
        let mut snapshot: serde_json::Value = serde_json::from_str(&routing_response()).unwrap();
        match policy {
            "manual-source" => snapshot["routing"]["routes"][0]["auto_switch"] = false.into(),
            "manual-target" => snapshot["routing"]["routes"][1]["auto_switch"] = false.into(),
            "disabled" => snapshot["routing"]["failover_enabled"] = false.into(),
            "version" => snapshot["routing"]["version"] = 99.into(),
            _ => {}
        }
        let (provider, server) = byok_mock(vec![
            (
                "get /v1/vault/routing ",
                if policy == "legacy" { 404 } else { 200 },
                snapshot.to_string(),
            ),
            (
                "x-jcode-provider: anthropic\r\n",
                200,
                credential(PRIMARY_SECRET),
            ),
            (PRIMARY_SECRET, 429, "rate limited".into()),
        ])
        .await;
        let error = provider.complete(&[], &[], "", None).await.err().unwrap();
        assert!(error.to_string().contains("429"), "{policy}: {error}");
        server.await.unwrap();
    }
}

#[tokio::test]
async fn byok_revision_mismatch_never_sends_secret_upstream() {
    for credential in [
        serde_json::json!({"secret": PRIMARY_SECRET, "routing_revision": 2}),
        serde_json::json!({"secret": PRIMARY_SECRET}),
    ] {
        let (provider, server) = byok_mock(vec![
            ("get /v1/vault/routing ", 200, routing_response()),
            (
                "x-jcode-provider: anthropic\r\n",
                200,
                credential.to_string(),
            ),
        ])
        .await;
        let error = provider.complete(&[], &[], "", None).await.err().unwrap();
        assert!(error.to_string().contains("revision changed"));
        assert!(!error.to_string().contains(PRIMARY_SECRET));
        server.await.unwrap();
    }
}

#[tokio::test]
async fn byok_alternate_revision_race_stops_before_using_reordered_secret() {
    let (provider, server) = byok_mock(vec![
        ("get /v1/vault/routing ", 200, routing_response()),
        (
            "x-jcode-provider: anthropic\r\n",
            200,
            credential(PRIMARY_SECRET),
        ),
        (PRIMARY_SECRET, 429, "rate limited".into()),
        (
            "x-jcode-provider: anthropic#2\r\n",
            200,
            serde_json::json!({"secret": ALTERNATE_SECRET, "routing_revision": 2}).to_string(),
        ),
    ])
    .await;
    let error = provider.complete(&[], &[], "", None).await.err().unwrap();
    assert!(error.is::<RoutingRevisionChanged>());
    server.await.unwrap();
}

#[tokio::test]
async fn byok_retry_hint_survives_sanitized_upstream_error() {
    let mut snapshot: serde_json::Value = serde_json::from_str(&routing_response()).unwrap();
    snapshot["routing"]["routes"][1]["auto_switch"] = false.into();
    let (provider, server) = byok_mock(vec![
        ("get /v1/vault/routing ", 200, snapshot.to_string()),
        ("x-jcode-provider: anthropic\r\n", 200, credential(PRIMARY_SECRET)),
        (PRIMARY_SECRET, 429, serde_json::json!({"retry_after_seconds": 30, "message": format!("rate limited {PRIMARY_SECRET}")}).to_string()),
    ]).await;
    let error = provider.complete(&[], &[], "", None).await.err().unwrap();
    let delay = jcode_provider_core::retry_after::retry_after_from_error(&error).unwrap();
    assert!(delay > std::time::Duration::from_secs(1));
    assert!(delay <= std::time::Duration::from_secs(30));
    assert!(!error.to_string().contains(PRIMARY_SECRET));
    server.await.unwrap();
}

#[tokio::test]
async fn byok_context_error_never_rotates_even_with_pool_consent() {
    let (provider, server) = byok_mock(vec![
        ("get /v1/vault/routing ", 200, routing_response()),
        (
            "x-jcode-provider: anthropic\r\n",
            200,
            credential(PRIMARY_SECRET),
        ),
        (PRIMARY_SECRET, 413, "context length exceeded".into()),
    ])
    .await;
    assert!(
        provider
            .complete(&[], &[], "", None)
            .await
            .err()
            .unwrap()
            .to_string()
            .contains("413")
    );
    server.await.unwrap();
}

#[tokio::test]
async fn byok_success_and_cooldown_survive_forks_and_slot_reordering() {
    let mut reordered: serde_json::Value = serde_json::from_str(&routing_response()).unwrap();
    reordered["routing_revision"] = 2.into();
    reordered["routing"]["routes"][0]["slot"] = "anthropic#2".into();
    reordered["routing"]["routes"][1]["slot"] = "anthropic".into();
    let success = serde_json::json!({"content": [], "stop_reason": "end_turn"}).to_string();
    let (provider, server) = byok_mock(vec![
        ("get /v1/vault/routing ", 200, routing_response()),
        (
            "x-jcode-provider: anthropic\r\n",
            200,
            credential(PRIMARY_SECRET),
        ),
        (
            PRIMARY_SECRET,
            429,
            r#"{"retry_after_seconds":30,"message":"rate limited"}"#.into(),
        ),
        (
            "x-jcode-provider: anthropic#2\r\n",
            200,
            credential(ALTERNATE_SECRET),
        ),
        (ALTERNATE_SECRET, 200, success.clone()),
        ("get /v1/vault/routing ", 200, reordered.to_string()),
        (
            "x-jcode-provider: anthropic\r\n",
            200,
            serde_json::json!({"secret": ALTERNATE_SECRET, "routing_revision": 2}).to_string(),
        ),
        (ALTERNATE_SECRET, 200, success),
    ])
    .await;
    drop(provider.complete(&[], &[], "", None).await.unwrap());
    drop(provider.fork().complete(&[], &[], "", None).await.unwrap());
    server.await.unwrap();
}

#[tokio::test]
async fn byok_priority_and_known_exhaustion_precede_manifest_order() {
    let mut snapshot: serde_json::Value = serde_json::from_str(&routing_response()).unwrap();
    snapshot["routing"]["routes"][0]["known_exhausted"] = true.into();
    snapshot["routing"]["routes"][1]["priority"] = 0.into();
    let (provider, server) = byok_mock(vec![
        ("get /v1/vault/routing ", 200, snapshot.to_string()),
        (
            "x-jcode-provider: anthropic#2\r\n",
            200,
            credential(ALTERNATE_SECRET),
        ),
        (
            ALTERNATE_SECRET,
            200,
            serde_json::json!({"content": [], "stop_reason":"end_turn"}).to_string(),
        ),
    ])
    .await;
    drop(provider.complete(&[], &[], "", None).await.unwrap());
    server.await.unwrap();
}

#[path = "serverless_reverse_worker_tests.rs"]
mod reverse_worker;

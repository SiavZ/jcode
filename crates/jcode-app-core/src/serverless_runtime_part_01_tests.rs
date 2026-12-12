// Purpose: Preserve the serverless runtime tests implementation in bounded source parts.

#[tokio::test]
async fn byok_automatic_source_rotates_but_manual_pin_does_not() {
    use futures::StreamExt;
    for automatic in [false, true] {
        let mut steps = vec![
            ("get /v1/vault/routing ", 200, openai_routing_response()),
            (
                "x-jcode-provider: openai\r\n",
                200,
                credential(PRIMARY_SECRET),
            ),
            (
                "sk-primary-regression-secret|model|gpt-future-native-2077|effort|high",
                429,
                "rate limit exceeded".into(),
            ),
        ];
        if automatic {
            steps.extend([
                (
                    "x-jcode-provider: openai#2\r\n",
                    200,
                    credential(ALTERNATE_SECRET),
                ),
                (
                    "sk-alternate-regression-secret|model|gpt-future-native-2077|effort|high",
                    200,
                    responses_sse("rotated"),
                ),
            ]);
        }
        let (provider, server) = openai_mock(steps).await;
        provider
            .set_model("openai-oauth@a:gpt-future-native-2077")
            .unwrap();
        provider.set_automatic_account_failover(automatic);
        provider.set_reasoning_effort("high").unwrap();
        let result = provider.complete(&[], &[], "", None).await;
        if automatic {
            let events: Vec<_> = result.unwrap().collect().await;
            assert!(events.iter().any(
                |event| matches!(event, Ok(StreamEvent::TextDelta(text)) if text == "rotated")
            ));
        } else {
            assert!(result.is_err());
        }
        server.await.unwrap();
    }
}

#[tokio::test]
async fn byok_openai_exact_legacy_oauth_refreshes_same_slot_once_on_initial_401() {
    use futures::StreamExt;
    let (provider, server) = openai_mock(vec![
        ("get /v1/vault/routing ", 200, openai_routing_response()),
        ("x-jcode-provider: openai#2\r\n", 200, credential(PRIMARY_SECRET)),
        ("authorization: bearer sk-primary-regression-secret|model|gpt-future-native-2077", 401, "token expired".into()),
        ("post /v1/vault/credential/refresh |rejected|sk-primary-regression-secret|slot|openai#2", 200,
            serde_json::json!({"secret":ALTERNATE_SECRET,"routing_revision":1,"account_id":"renewed-account"}).to_string()),
        ("authorization: bearer sk-alternate-regression-secret|model|gpt-future-native-2077", 200, responses_sse("renewed native response")),
    ]).await;
    provider
        .set_model("openai-oauth@b:gpt-future-native-2077")
        .unwrap();
    let events: Vec<_> = provider
        .complete(&[], &[], "", None)
        .await
        .unwrap()
        .collect()
        .await;
    assert!(events.iter().all(Result::is_ok), "{events:?}");
    assert!(events.iter().any(|event| matches!(event, Ok(StreamEvent::TextDelta(text)) if text == "renewed native response")));
    server.await.unwrap();
}

#[tokio::test]
async fn byok_openai_explicit_api_identity_does_not_refresh_401() {
    let mut routing: serde_json::Value = serde_json::from_str(&openai_routing_response()).unwrap();
    routing["routing"]["failover_enabled"] = false.into();
    routing["routing"]["routes"][0]["account_key"] = "openai-api".into();
    let (provider, server) = openai_mock(vec![
        ("get /v1/vault/routing ", 200, routing.to_string()),
        (
            "x-jcode-provider: openai\r\n",
            200,
            credential(PRIMARY_SECRET),
        ),
        (
            PRIMARY_SECRET,
            401,
            format!("invalid API key {PRIMARY_SECRET} {TEST_GRANT}"),
        ),
    ])
    .await;
    let error = provider.complete(&[], &[], "", None).await.err().unwrap();
    assert!(error.to_string().contains("401"));
    assert!(!error.to_string().contains("renewal"));
    assert!(!error.to_string().contains(PRIMARY_SECRET));
    assert!(!error.to_string().contains(TEST_GRANT));
    server.await.unwrap();
}

#[tokio::test]
async fn byok_openai_second_401_does_not_refresh_again_or_leak_either_snapshot() {
    let (provider, server) = openai_mock(vec![
        ("get /v1/vault/routing ", 200, openai_routing_response()),
        (
            "x-jcode-provider: openai\r\n",
            200,
            credential(PRIMARY_SECRET),
        ),
        (PRIMARY_SECRET, 401, "token expired".into()),
        (
            "post /v1/vault/credential/refresh |rejected|sk-primary-regression-secret|slot|openai",
            200,
            credential(ALTERNATE_SECRET),
        ),
        (
            ALTERNATE_SECRET,
            401,
            format!("invalid {PRIMARY_SECRET} {ALTERNATE_SECRET} {TEST_GRANT}"),
        ),
    ])
    .await;
    provider
        .set_model("openai-oauth@a:gpt-future-native-2077")
        .unwrap();
    let error = provider.complete(&[], &[], "", None).await.err().unwrap();
    assert!(error.to_string().contains("401"));
    for secret in [PRIMARY_SECRET, ALTERNATE_SECRET, TEST_GRANT] {
        assert!(!error.to_string().contains(secret));
    }
    server.await.unwrap();
}

#[tokio::test]
async fn byok_openai_late_auth_error_never_replays_after_text() {
    use futures::StreamExt;
    let body = format!(
        "data: {}\n\ndata: {}\n\n",
        serde_json::json!({"type":"response.output_text.delta","delta":"already emitted"}),
        serde_json::json!({"type":"response.failed","response":{"error":{"message":format!("401 {PRIMARY_SECRET} {TEST_GRANT}")}}}),
    );
    let (provider, server) = openai_mock(vec![
        ("get /v1/vault/routing ", 200, openai_routing_response()),
        (
            "x-jcode-provider: openai\r\n",
            200,
            credential(PRIMARY_SECRET),
        ),
        (PRIMARY_SECRET, 200, body),
    ])
    .await;
    let events: Vec<_> = provider
        .complete(&[], &[], "", None)
        .await
        .unwrap()
        .collect()
        .await;
    assert!(events.iter().any(
        |event| matches!(event, Ok(StreamEvent::TextDelta(text)) if text == "already emitted")
    ));
    assert!(
        events
            .iter()
            .any(|event| event.is_err() || matches!(event, Ok(StreamEvent::Error { .. })))
    );
    let errors = format!("{events:?}");
    assert!(!errors.contains(PRIMARY_SECRET));
    assert!(!errors.contains(TEST_GRANT));
    server.await.unwrap();
}

#[tokio::test]
async fn byok_openai_native_retry_hint_survives_error_redaction() {
    let mut routing: serde_json::Value = serde_json::from_str(&openai_routing_response()).unwrap();
    routing["routing"]["failover_enabled"] = false.into();
    routing["routing"]["routes"][0]["account_key"] = "openai-api".into();
    let (provider, server) = openai_mock(vec![
        ("get /v1/vault/routing ", 200, routing.to_string()),
        ("x-jcode-provider: openai\r\n", 200, credential(PRIMARY_SECRET)),
        (PRIMARY_SECRET, 429, serde_json::json!({"retry_after_seconds":30,"message":format!("rate limited {PRIMARY_SECRET} {TEST_GRANT}")}).to_string()),
    ]).await;
    let error = provider.complete(&[], &[], "", None).await.err().unwrap();
    let delay = jcode_provider_core::retry_after::retry_after_from_error(&error).unwrap();
    assert!(delay > std::time::Duration::from_secs(1));
    assert!(delay <= std::time::Duration::from_secs(30));
    assert!(!format!("{error:#}").contains(PRIMARY_SECRET));
    assert!(!format!("{error:#}").contains(TEST_GRANT));
    server.await.unwrap();
}

#[tokio::test]
async fn byok_anthropic_post_output_error_never_retries_or_rolls_back() {
    use futures::StreamExt;
    let body = format!(
        "event: content_block_delta\ndata: {}\n\nevent: error\ndata: {}\n\n",
        serde_json::json!({"index":0,"delta":{"type":"text_delta","text":"partial output"}}),
        serde_json::json!({"type":"overloaded_error","message":format!("429 overloaded {PRIMARY_SECRET} {TEST_GRANT}")}),
    );
    let (provider, server) = byok_mock(vec![
        ("get /v1/vault/routing ", 200, routing_response()),
        (
            "x-jcode-provider: anthropic\r\n",
            200,
            credential(PRIMARY_SECRET),
        ),
        (PRIMARY_SECRET, 200, body),
    ])
    .await;
    let stream = provider.complete(&[], &[], "", None).await.unwrap();
    let events: Vec<_> = tokio::time::timeout(std::time::Duration::from_secs(2), stream.collect())
        .await
        .expect("tenant stream must never replay partial output");
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(event, Ok(StreamEvent::TextDelta(_))))
            .count(),
        1
    );
    assert!(events.iter().any(Result::is_err));
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, Ok(StreamEvent::RetryRollback { .. })))
    );
    let errors = format!("{events:?}");
    assert!(!errors.contains(PRIMARY_SECRET));
    assert!(!errors.contains(TEST_GRANT));
    server.await.unwrap();
}

#[test]
fn byok_rotation_only_handles_account_specific_failures() {
    for message in [
        "429 rate limited",
        "401 unauthorized",
        "usage_limit_reached",
    ] {
        assert!(byok_error_should_rotate(&anyhow::anyhow!(message)));
    }
    for message in [
        "413 context length exceeded",
        "429 context window exceeded",
        "connection reset",
        "timeout",
        "invalid request",
    ] {
        assert!(!byok_error_should_rotate(&anyhow::anyhow!(message)));
    }
    let transport = reqwest::Client::new().get("http://[").build().unwrap_err();
    assert!(!byok_error_should_rotate(&anyhow::Error::new(transport)));
}

fn routing_response() -> String {
    serde_json::json!({
        "routing_revision": 1,
        "routing": {
            "version": 1,
            "failover_enabled": true,
            "routes": [
                {"slot": "anthropic", "account_key": "claude:a", "provider": "anthropic", "priority": 1, "auto_switch": true},
                {"slot": "anthropic#2", "account_key": "claude:b", "provider": "anthropic", "priority": 1, "auto_switch": true}
            ]
        }
    }).to_string()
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

#[tokio::test]
async fn byok_429_rotates_to_alternate_and_returns_events() {
    use futures::StreamExt;
    let (provider, server) = byok_mock(vec![
        ("get /v1/vault/routing ", 200, routing_response()),
        (
            "x-jcode-provider: anthropic\r\n",
            200,
            credential(PRIMARY_SECRET),
        ),
        (PRIMARY_SECRET, 429, "rate limited".to_string()),
        (
            "x-jcode-provider: anthropic#2\r\n",
            200,
            credential(ALTERNATE_SECRET),
        ),
        (
            ALTERNATE_SECRET,
            200,
            serde_json::json!({
                "content": [{"type": "text", "text": "alternate succeeded"}],
                "stop_reason": "end_turn"
            })
            .to_string(),
        ),
    ])
    .await;
    let mut events = provider.complete(&[], &[], "", None).await.unwrap();
    let mut text = String::new();
    let mut ended = false;
    let mut connection = false;
    while let Some(event) = events.next().await {
        match event.unwrap() {
            StreamEvent::TextDelta(delta) => text.push_str(&delta),
            StreamEvent::MessageEnd { stop_reason } => {
                ended = stop_reason.as_deref() == Some("end_turn")
            }
            StreamEvent::ConnectionType { .. } => connection = true,
            _ => {}
        }
    }
    assert_eq!(text, "alternate succeeded");
    assert!(ended);
    assert!(
        connection,
        "native connection metadata must not be discarded"
    );
    server.await.unwrap();
}

#[tokio::test]
async fn byok_nonretryable_error_does_not_rotate_or_leak_secrets() {
    let (provider, server) = byok_mock(vec![
        ("get /v1/vault/routing ", 200, routing_response()),
        (
            "x-jcode-provider: anthropic\r\n",
            200,
            credential(PRIMARY_SECRET),
        ),
        (
            PRIMARY_SECRET,
            400,
            format!("invalid request {PRIMARY_SECRET} {TEST_GRANT}"),
        ),
    ])
    .await;
    let error = match provider.complete(&[], &[], "", None).await {
        Err(error) => format!("{error:#}"),
        Ok(_) => panic!("expected nonretryable upstream error"),
    };
    assert!(error.contains("400"));
    assert!(error.contains("invalid request"));
    assert!(!error.contains(PRIMARY_SECRET));
    assert!(!error.contains(TEST_GRANT));
    server.await.unwrap();
}

#[tokio::test]
async fn byok_missing_alternate_preserves_last_upstream_error_without_secrets() {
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
            format!("rate limited {PRIMARY_SECRET} {TEST_GRANT}"),
        ),
        (
            "x-jcode-provider: anthropic#2\r\n",
            404,
            format!("missing {ALTERNATE_SECRET} {TEST_GRANT}"),
        ),
    ])
    .await;
    let error = match provider.complete(&[], &[], "", None).await {
        Err(error) => format!("{error:#}"),
        Ok(_) => panic!("expected final upstream error"),
    };
    assert!(error.contains("429"));
    assert!(error.contains("rate limited"));
    for secret in [PRIMARY_SECRET, ALTERNATE_SECRET, TEST_GRANT] {
        assert!(!error.contains(secret));
    }
    server.await.unwrap();
}

#[tokio::test]
async fn byok_missing_primary_does_not_expose_proxy_body() {
    let (provider, server) = byok_mock(vec![
        ("get /v1/vault/routing ", 200, routing_response()),
        (
            "x-jcode-provider: anthropic\r\n",
            404,
            format!("{PRIMARY_SECRET} {TEST_GRANT}"),
        ),
    ])
    .await;
    let error = match provider.complete(&[], &[], "", None).await {
        Err(error) => format!("{error:#}"),
        Ok(_) => panic!("expected missing credential"),
    };
    assert!(error.contains("404"));
    assert!(!error.contains(PRIMARY_SECRET));
    assert!(!error.contains(TEST_GRANT));
    server.await.unwrap();
}

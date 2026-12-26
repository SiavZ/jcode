// Purpose: Exercise worker reattachment across JSON and streaming handoffs.
// Invariants: Honor stop during reattachment before submitting the continuation.
// Outbound module/file tree:
// crates/jcode-app-core/src/serverless_client/handoff/resume_tests.rs
// ├── crates/jcode-app-core/src/serverless_client.rs
// ├── crates/jcode-app-core/src/serverless_client/cancellation.rs
// ├── crates/jcode-app-core/src/serverless_client/conversation.rs
// ├── crates/jcode-app-core/src/serverless_client/exact_route.rs
// ├── crates/jcode-app-core/src/serverless_client/exec_worker.rs
// ├── crates/jcode-app-core/src/serverless_client/handoff.rs
// ├── crates/jcode-app-core/src/serverless_client/handoff_tests.rs
// ├── crates/jcode-app-core/src/turn_cancel_registry.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: std [test]
// ├── external: tokio [test]
// └── external: uuid [test]
use super::*;

#[tokio::test]
async fn native_turn_reattaches_across_json_and_sse_handoffs() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let provider = ServerlessGatewayProvider {
        inference: None,
        gateway_url: format!("http://{}", listener.local_addr().unwrap()),
        grant: "grant".to_string(),
        grant_lifecycle: None,
        selection: std::sync::Mutex::new(exact_route::Selection::new("anthropic".into())),
        serving: Default::default(),
        interrupts: Default::default(),
        execution: exec_worker::ExecutionWorker::new(std::env::current_dir().unwrap()),
    };
    provider.set_session_id("rolling_session");
    let server = async {
        let mut previous = None;
        let mut original = Vec::new();
        let mut id = String::new();
        let mut token = String::new();
        for stage in 0..3 {
            let (mut worker, headers) = next_request(&listener).await;
            assert!(headers.starts_with("POST /v1/sessions/rolling_session/worker "));
            assert_eq!(
                header(&headers, CLIENT_ENV_HEADER),
                provider.execution.client_env.to_string()
            );
            assert_eq!(header(&headers, GRANT_HEADER), "grant");
            worker.get_mut().write_all(b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: jcode-exec-worker\r\nConnection: Upgrade\r\n\r\n").await.unwrap();
            if let Some(mut old) = previous.replace(worker) {
                assert_eq!(old.read_line(&mut String::new()).await.unwrap(), 0);
            }
            if stage == 0 {
                let (mut health, headers) = next_request(&listener).await;
                assert!(headers.starts_with("GET /health "));
                reply(
                    &mut health,
                    "application/json",
                    r#"{"capabilities":["turn_context.v1","turns.cancel.v1"]}"#,
                )
                .await;
            }
            let (mut socket, headers) = next_request(&listener).await;
            assert_eq!(header(&headers, "x-jcode-handoff"), "v1");
            assert_eq!(header(&headers, SERVING_MODEL_HEADER), "1");
            assert_eq!(header(&headers, RESPONSE_USAGE_HEADER), "1");
            assert_eq!(
                header(&headers, CAPABILITIES_HEADER),
                "turns.v1,turns.recovery.v1"
            );
            assert_eq!(header(&headers, GRANT_HEADER), "grant");
            let mut body = vec![0; header(&headers, "content-length").parse().unwrap()];
            socket.read_exact(&mut body).await.unwrap();
            if stage == 0 {
                assert!(headers.starts_with("POST /v1/sessions/rolling_session/turn "));
                assert!(!headers.contains("x-jcode-resume"));
                original = body;
                id = header(&headers, TURN_ID_HEADER).to_owned();
            } else {
                assert!(headers.starts_with("POST /v1/sessions/rolling_session/resume "));
                assert_eq!(header(&headers, "x-jcode-resume"), token);
                assert_eq!(header(&headers, TURN_ID_HEADER), id);
                assert!(!headers.contains(SUPERSEDE_STALE_TURN_HEADER));
                assert_eq!(body, original);
            }
            token = uuid::Uuid::new_v4().to_string();
            let handoff = json!({"handoff":token}).to_string();
            if stage == 0 {
                reply(&mut socket, "application/json", &handoff).await;
            } else {
                let (text, body) = if stage == 1 {
                    ("before", handoff)
                } else {
                    (
                        "after",
                        json!({"response":"after!","served_account":"claude:test", "served_model":"claude-final",
                         "response_usage":{"input_tokens":7,"output_tokens":1,"cache_read_input_tokens":0,"input_includes_cache":false}}).to_string(),
                    )
                };
                let account = if stage == 1 {
                    "anthropic-api"
                } else {
                    "claude:test"
                };
                let progress = json!({"type":"progress", "seq":1, "served_account":account,
                    "served_model":"claude-live", "input_tokens":120, "output_tokens":55,
                    "events":[{"kind":"text","text":text}]});
                let end = json!({"type":"end","status":"200 OK","body":body});
                reply(
                    &mut socket,
                    "text/event-stream",
                    &format!("data: {progress}\n\ndata: {end}\n\n"),
                )
                .await;
            }
        }
    };
    let client = async {
        let mut stream = provider
            .complete(&[Message::user("hello")], &[], "", None)
            .await
            .unwrap();
        use jcode_provider_core::ResolvedCredential;
        for (expected, account, credential) in [
            ("before", "anthropic-api", ResolvedCredential::ApiKey),
            ("after", "claude:test", ResolvedCredential::Oauth),
        ] {
            assert!(matches!(stream.next().await.unwrap().unwrap(),
                StreamEvent::ServingAccount { account_key } if account_key == account));
            assert_eq!(provider.serving_account_key().as_deref(), Some(account));
            assert_eq!(provider.active_resolved_credential(), Some(credential));
            assert_eq!(provider.serving_model(), None);
            assert!(matches!(stream.next().await.unwrap().unwrap(),
                StreamEvent::ResolvedModel { model } if model == "claude-live"));
            assert_eq!(provider.serving_model().as_deref(), Some("claude-live"));
            assert!(
                matches!(stream.next().await.unwrap().unwrap(),StreamEvent::TextDelta(text) if text == expected)
            );
        }
        assert!(matches!(stream.next().await.unwrap().unwrap(),
            StreamEvent::ResolvedModel { model } if model == "claude-final"));
        assert_eq!(provider.serving_model().as_deref(), Some("claude-final"));
        assert!(
            matches!(stream.next().await.unwrap().unwrap(), StreamEvent::TextDelta(text) if text == "!")
        );
        assert!(matches!(
            stream.next().await.unwrap().unwrap(),
            StreamEvent::InputIncludesCache(false)
        ));
        assert!(matches!(
            stream.next().await.unwrap().unwrap(),
            StreamEvent::TokenUsage {
                input_tokens: Some(7),
                output_tokens: Some(1),
                cache_read_input_tokens: Some(0),
                cache_creation_input_tokens: None,
            }
        ));
        assert!(matches!(
            stream.next().await.unwrap().unwrap(),
            StreamEvent::MessageEnd { .. }
        ));
        assert_eq!(
            provider.serving_account_key().as_deref(),
            Some("claude:test")
        );
    };
    tokio::time::timeout(Duration::from_secs(180), async {
        tokio::join!(server, client);
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn stop_during_handoff_prevents_continuation_submission() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let gateway = format!("http://{}", listener.local_addr().unwrap());
    let session = "rolling_cancel_session";
    let id = uuid::Uuid::new_v4().to_string();
    let turn = Submission {
        gateway_url: &gateway,
        session_id: session,
        grant: "grant",
        turn_id: &id,
        request: TurnRequest {
            plan_title: None,
            provider: "anthropic".into(),
            prompt: "hello".into(),
            context: None,
        },
        native: None,
        progress_mode: conversation::ProgressMode::Stream,
        vault_sync: Default::default(),
        supersede_stale: None,
        cancel: cancellation::register(
            &build_client(&gateway, None).unwrap(),
            &gateway,
            session,
            "grant",
            &id,
        ),
    };
    crate::turn_cancel_registry::remote::fire(session);
    let token = uuid::Uuid::new_v4().to_string();
    let result = turn.attempt(Some(&token)).await;
    assert!(
        result
            .err()
            .unwrap()
            .to_string()
            .contains("cancelled before remote submission")
    );
    let (mut cancel, headers) =
        tokio::time::timeout(Duration::from_secs(180), next_request(&listener))
            .await
            .unwrap();
    assert!(headers.starts_with(&format!("POST /v1/sessions/{session}/turns/{id}/cancel ")));
    assert_eq!(header(&headers, GRANT_HEADER), "grant");
    reply(&mut cancel, "application/json", "{}").await;
}

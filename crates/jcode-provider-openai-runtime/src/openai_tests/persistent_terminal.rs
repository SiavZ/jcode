// Purpose: Inspect continuation frames when a terminal event repeats or omits streamed output.
// Invariants: Never resend response-owned output or attach API cache options to OAuth frames.
// Outbound module/file tree:
// crates/jcode-provider-openai-runtime/src/openai_tests/persistent_terminal.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime/continuation.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/websocket_prewarm.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_websocket_prewarm.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_ws_connect.rs
// ├── crates/jcode-provider-openai-runtime/src/ws_input.rs
// ├── external: futures [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tokio [test]
// └── external: tokio-tungstenite [test]

// Synthetic two-turn wire regression: the saved cursor covers request input,
// while previous_response_id also owns the response output appended after it.
#[tokio::test]
async fn persistent_delta_wire_excludes_saved_response_output() {
    assert_delta_wire_excludes_saved_response_output(false, false).await;
}

#[tokio::test]
async fn persistent_delta_wire_preserves_output_before_empty_completion() {
    assert_delta_wire_excludes_saved_response_output(true, false).await;
}

#[tokio::test]
async fn persistent_delta_wire_oauth_does_not_add_cache_options() {
    assert_delta_wire_excludes_saved_response_output(true, true).await;
}

async fn assert_delta_wire_excludes_saved_response_output(empty_completion: bool, oauth: bool) {
    let _env_lock = jcode_base::storage::lock_test_env();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let user = serde_json::json!({"type":"message", "role":"user", "content":[{"type":"input_text", "text":"original"}]});
    let next = serde_json::json!({"type":"message", "role":"user", "content":[{"type":"input_text", "text":"next"}]});
    let assistant = serde_json::json!({"type":"message", "role":"assistant", "phase":"commentary", "content":[{"type":"output_text", "text":"Working"}]});
    let call = serde_json::json!({"type":"function_call", "call_id":"call_wire", "name":"read", "arguments":"{}"});
    let callback =
        serde_json::json!({"type":"function_call_output", "call_id":"call_wire", "output":"done"});
    let injected = serde_json::json!({"type":"message", "role":"assistant", "content":[{"type":"output_text", "text":"Client history"}]});
    let output = vec![assistant.clone(), call.clone()];
    let expected_delta = vec![callback.clone(), injected.clone()];
    let server = tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.unwrap();
        let mut ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
        for turn in 0..2 {
            let request: Value = loop {
                match ws.next().await.unwrap().unwrap() {
                    WsMessage::Text(text) => break serde_json::from_str(&text).unwrap(),
                    WsMessage::Ping(payload) => ws.send(WsMessage::Pong(payload)).await.unwrap(),
                    _ => {}
                }
            };
            // Check the actual serialized continuation, not a reconstruction
            // of it. Tool callbacks and empty completion payloads must not
            // change the routing key or the static cacheable prefix.
            assert_eq!(request["prompt_cache_key"], "wire-session");
            assert_eq!(request["instructions"], "stable system");
            assert_eq!(request["tools"], serde_json::json!([]));
            if oauth {
                assert!(request.get("prompt_cache_options").is_none());
            } else {
                assert_eq!(request["prompt_cache_options"]["mode"], "implicit");
                assert_eq!(
                    request["prompt_cache_options"]["comparison_response_id"],
                    if turn == 0 {
                        "resp_previous"
                    } else {
                        "resp_wire_0"
                    },
                );
            }
            if turn == 1 {
                assert_eq!(request["previous_response_id"], "resp_wire_0");
                assert_eq!(request["input"], serde_json::json!(expected_delta));
            }
            let id = format!("resp_wire_{turn}");
            ws.send(WsMessage::Text(
                serde_json::json!({"type":"response.created", "response":{"id":id}}).to_string(),
            ))
            .await
            .unwrap();
            if turn == 0 {
                for item in &output {
                    ws.send(WsMessage::Text(
                        serde_json::json!({"type":"response.output_item.done", "item":item})
                            .to_string(),
                    ))
                    .await
                    .unwrap();
                }
            }
            ws.send(WsMessage::Text(serde_json::json!({"type":"response.completed", "response":{"id":id, "status":"completed", "output": if turn == 0 && !empty_completion {output.clone()} else {vec![]}}}).to_string())).await.unwrap();
        }
        while ws.next().await.is_some() {}
    });
    let (ws_stream, _) = connect_ws(format!("ws://{addr}")).await.unwrap();
    let mut creds = prewarm_test_credentials();
    if oauth {
        creds.refresh_token = "fixture-refresh".into();
    }
    let identity = openai_websocket_prewarm::prewarm_identity(&creds, Some("gpt-5.6-sol"), None);
    let credentials = Arc::new(RwLock::new(creds));
    let state = Arc::new(Mutex::new(Some(PersistentWsState {
        ws_stream,
        identity,
        cache_key: Some("wire-session".into()),
        last_response_id: "resp_previous".into(),
        connected_at: Instant::now(),
        last_activity_at: Instant::now(),
        last_response_completed_at: Instant::now(),
        message_count: 1,
        last_input_item_count: 1,
        last_input_item_hashes: persistent_ws_input_item_hashes(std::slice::from_ref(&user)),
        last_response_output: Vec::new(),
    })));
    let (tx, mut rx) = mpsc::channel(100);
    let mut input = vec![user, next];
    tokio::time::timeout(Duration::from_secs(3), async {
        for turn in 0..2 {
            let mut request = serde_json::json!({
                "model":"gpt-5.6-sol",
                "prompt_cache_key":"wire-session",
                "instructions":"stable system",
                "tools":[],
            });
            if !oauth {
                request["prompt_cache_options"] = serde_json::json!({"mode":"implicit"});
            }
            assert!(matches!(
                try_persistent_ws_continuation(
                    &state,
                    &credentials,
                    &request,
                    &input,
                    input.len(),
                    &tx
                )
                .await,
                PersistentWsResult::Success
            ));
            if turn == 0 {
                // A commentary stop would make the agent discard this call,
                // leaving the socket with an unanswered tool and no usable delta.
                let mut completed_calls = Vec::new();
                let mut stops = Vec::new();
                while let Ok(event) = rx.try_recv() {
                    match event.unwrap() {
                        StreamEvent::ToolUseEndFor { id } => completed_calls.push(id),
                        StreamEvent::MessageEnd { stop_reason } => stops.push(stop_reason),
                        _ => {}
                    }
                }
                assert_eq!(completed_calls, ["call_wire"]);
                assert_eq!(stops, [None]);
                assert_eq!(
                    state
                        .lock()
                        .await
                        .as_ref()
                        .unwrap()
                        .last_response_output
                        .len(),
                    2
                );
                input.extend([
                    assistant.clone(),
                    call.clone(),
                    callback.clone(),
                    injected.clone(),
                ]);
            }
        }
        assert!(
            state
                .lock()
                .await
                .as_ref()
                .unwrap()
                .last_response_output
                .is_empty()
        );
    })
    .await
    .expect("two continuation turns should complete");
    server.abort();
}

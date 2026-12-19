// Purpose: Change a credential while a continuation waits for the socket or a send opportunity.
// Invariants: A canceled response and a socket bound to a different login must not be reused.
// Outbound module/file tree:
// crates/jcode-provider-openai-runtime/src/openai_tests/socket_identity.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime/continuation.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/websocket_prewarm.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_websocket_prewarm.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_ws_connect.rs
// ├── crates/jcode-provider-openai-runtime/src/ws_input.rs
// ├── external: futures [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tokio [test]
// └── external: tokio-tungstenite [test]

#[tokio::test]
async fn persistent_ws_does_not_reuse_response_cancelled_before_completion() {
    let _env_lock = jcode_base::storage::lock_test_env();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind test websocket listener");
    let addr = listener.local_addr().expect("listener local addr");
    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.expect("accept websocket client");
        let mut ws = tokio_tungstenite::accept_async(stream)
            .await
            .expect("accept websocket handshake");
        let request = ws
            .next()
            .await
            .expect("receive continuation request")
            .expect("valid continuation request");
        assert!(matches!(request, WsMessage::Text(_)));
        ws.send(WsMessage::Text(
            r#"{"type":"response.created","response":{"id":"resp_cancelled"}}"#.into(),
        ))
        .await
        .expect("send response.created");
        ws.send(WsMessage::Text(
            r#"{"type":"response.output_text.delta","delta":"partial"}"#.into(),
        ))
        .await
        .expect("send partial response event");
    });

    let (client_ws, _) = connect_ws(format!("ws://{}", addr))
        .await
        .expect("connect websocket client");
    let persistent_ws = Arc::new(Mutex::new(Some(PersistentWsState {
        ws_stream: client_ws,
        identity: openai_websocket_prewarm::prewarm_identity(
            &prewarm_test_credentials(),
            None,
            None,
        ),
        cache_key: None,
        last_response_id: "resp_previous".to_string(),
        connected_at: Instant::now(),
        last_activity_at: Instant::now(),
        last_response_completed_at: Instant::now(),
        message_count: 1,
        last_input_item_count: 1,
        last_response_output: Vec::new(),
        last_input_item_hashes: persistent_ws_input_item_hashes(&[
            serde_json::json!({"type":"message","role":"user","content":"first"}),
        ]),
    })));
    let (tx, rx) = mpsc::channel(1);
    drop(rx); // Mirrors a soft interrupt cancelling the active stream consumer.

    let result = try_persistent_ws_continuation(
        &persistent_ws,
        &Arc::new(RwLock::new(prewarm_test_credentials())),
        &serde_json::json!({"model": "gpt-5.6-sol"}),
        &[
            serde_json::json!({"type": "message", "role": "user", "content": "first"}),
            serde_json::json!({"type": "message", "role": "user", "content": "interrupt"}),
        ],
        2,
        &tx,
    )
    .await;

    assert!(matches!(result, PersistentWsResult::Success));
    assert!(
        persistent_ws.lock().await.is_none(),
        "an incomplete response may contain unseen tool calls and must not be reused"
    );
    server.await.expect("test websocket server");
}

#[tokio::test]
async fn persistent_ws_rejects_identity_changed_by_another_fork() {
    let _env_lock = jcode_base::storage::lock_test_env();
    let (state, server) = test_persistent_ws_state().await;
    let persistent_ws = Arc::new(Mutex::new(Some(state)));
    let mut credentials = prewarm_test_credentials();
    credentials.access_token = "another-account-token".into();
    let (tx, _rx) = mpsc::channel(10);
    let result = try_persistent_ws_continuation(
        &persistent_ws,
        &Arc::new(RwLock::new(credentials)),
        &serde_json::json!({"model":"gpt-5.6-sol"}),
        &[
            serde_json::json!({"role":"user", "content":"previous"}),
            serde_json::json!({"role":"user", "content":"new account"}),
        ],
        2,
        &tx,
    )
    .await;
    assert!(matches!(result, PersistentWsResult::NotAvailable));
    assert!(persistent_ws.lock().await.is_none());
    tokio::time::timeout(Duration::from_secs(1), server)
        .await
        .expect("stale authenticated socket should close")
        .expect("server task");
}

#[tokio::test]
async fn persistent_ws_rechecks_identity_after_presend_backpressure() {
    let _env_lock = jcode_base::storage::lock_test_env();
    let (state, server) = test_persistent_ws_state().await;
    let persistent_ws = Arc::new(Mutex::new(Some(state)));
    let credentials = Arc::new(RwLock::new(prewarm_test_credentials()));
    let (tx, mut rx) = mpsc::channel(1);
    let socket = Arc::clone(&persistent_ws);
    let shared_credentials = Arc::clone(&credentials);
    let continuation = tokio::spawn(async move {
        try_persistent_ws_continuation(
            &socket,
            &shared_credentials,
            &serde_json::json!({"model":"gpt-5.6-sol"}),
            &[
                serde_json::json!({"role":"user", "content":"previous"}),
                serde_json::json!({"role":"user", "content":"new account"}),
            ],
            2,
            &tx,
        )
        .await
    });
    // The initial identity check has passed. The SendingRequest event is
    // blocked behind ConnectionType in our one-slot channel on this runtime.
    let event = tokio::time::timeout(Duration::from_secs(1), rx.recv())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(matches!(event, StreamEvent::ConnectionType { .. }));
    credentials.write().await.access_token = "changed-before-send".into();
    tokio::time::timeout(Duration::from_secs(1), async {
        while rx.recv().await.is_some() {}
    })
    .await
    .expect("changed credentials must stop continuation without generation");
    assert!(matches!(
        continuation.await.unwrap(),
        PersistentWsResult::NotAvailable
    ));
    assert!(persistent_ws.lock().await.is_none());
    tokio::time::timeout(Duration::from_secs(1), server)
        .await
        .expect("stale socket must close before generation")
        .unwrap();
}

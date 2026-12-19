// Purpose: Exercise unseen tool completion, canceled keepalives and callers waiting on the socket mutex.
// Invariants: A canceled waiter preserves the current owner. An old keepalive cannot invalidate a replacement.
// Outbound module/file tree:
// crates/jcode-provider-openai-runtime/src/openai_tests/persistent_cancellation.rs
// ├── crates/jcode-base/src/provider/models/model_catalog_state.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_provider_impl/provider.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime/continuation.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/websocket_prewarm.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_websocket_prewarm.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_ws_connect.rs
// ├── crates/jcode-provider-openai-runtime/src/ws_input.rs
// ├── crates/jcode-provider-openai-runtime/src/ws_keepalive.rs
// ├── external: futures [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tokio [test]
// └── external: tokio-tungstenite [test]

// Synthetic loopback regressions. No live account, model, or transcript data.
#[tokio::test]
async fn persistent_cancellation_completed_unseen_tool_forces_full_replay() {
    let _env_lock = jcode_base::storage::lock_test_env();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let input = vec![
        serde_json::json!({"role":"user","content":"original"}),
        serde_json::json!({"role":"user","content":"next"}),
    ];
    let expected_input = input.clone();
    let server = tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.unwrap();
        let mut ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
        let replay: Value =
            serde_json::from_str(ws.next().await.unwrap().unwrap().to_text().unwrap()).unwrap();
        assert!(replay.get("previous_response_id").is_none());
        assert!(replay.get("stream").is_none());
        assert!(replay.get("background").is_none());
        assert_eq!(replay["input"], serde_json::json!(expected_input));
        assert_eq!(
            replay["metadata"],
            serde_json::json!({"fixture":"full_request_field"})
        );
        for event in [
            serde_json::json!({"type":"response.created","response":{"id":"resp_recovered"}}),
            serde_json::json!({"type":"response.completed","response":{"id":"resp_recovered","status":"completed","output":[]}}),
        ] {
            ws.send(WsMessage::Text(event.to_string())).await.unwrap();
        }
    });
    let (ws_stream, _) = connect_ws(format!("ws://{addr}")).await.unwrap();
    let persistent = Arc::new(Mutex::new(Some(PersistentWsState {
        ws_stream,
        identity: openai_websocket_prewarm::prewarm_identity(
            &prewarm_test_credentials(),
            None,
            None,
        ),
        cache_key: None,
        last_response_id: "resp_completed_before_cancel".into(),
        connected_at: Instant::now(),
        last_activity_at: Instant::now(),
        last_response_completed_at: Instant::now(),
        message_count: 1,
        last_input_item_count: 1,
        last_input_item_hashes: persistent_ws_input_item_hashes(&input[..1]),
        last_response_output: vec![
            serde_json::json!({"type":"function_call","call_id":"unseen","name":"bash","arguments":"{}"}),
        ],
    })));
    let request = serde_json::json!({"model":"gpt-5.6-sol", "input":input,
        "stream":true,"background":false,"previous_response_id":"must-not-reuse",
        "metadata":{"fixture":"full_request_field"}});
    let (tx, _rx) = mpsc::channel(32);
    let result = try_persistent_ws_continuation(
        &persistent,
        &Arc::new(RwLock::new(prewarm_test_credentials())),
        &request,
        &input,
        input.len(),
        &tx,
    )
    .await;
    assert!(matches!(result, PersistentWsResult::Success));
    assert_eq!(
        persistent.lock().await.as_ref().unwrap().last_response_id,
        "resp_recovered"
    );
    server.await.unwrap();
}

#[tokio::test]
async fn persistent_cancellation_old_keepalive_preserves_replacement() {
    let _env_lock = jcode_base::storage::lock_test_env();
    let (state, server) = test_persistent_ws_state().await;
    let old_connection = state.connected_at - Duration::from_secs(1);
    let persistent = Arc::new(Mutex::new(Some(state)));
    let keepalive = spawn_persistent_ws_keepalive_with_interval(
        Arc::downgrade(&persistent),
        old_connection,
        "fixture".to_string(),
        Duration::from_millis(1),
    );
    tokio::time::timeout(Duration::from_secs(1), keepalive)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        persistent.lock().await.as_ref().unwrap().last_response_id,
        "resp_test"
    );
    server.abort();
}

#[tokio::test]
async fn persistent_cancellation_keepalive_abort_invalidates_before_handoff() {
    let _env_lock = jcode_base::storage::lock_test_env();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (ping_tx, ping_rx) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.unwrap();
        let mut ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
        assert!(matches!(
            ws.next().await.unwrap().unwrap(),
            WsMessage::Ping(_)
        ));
        ping_tx.send(()).unwrap();
        std::future::pending::<()>().await;
        drop(ws);
    });
    let (ws_stream, _) = connect_ws(format!("ws://{addr}")).await.unwrap();
    let connected_at = Instant::now();
    let persistent = Arc::new(Mutex::new(Some(PersistentWsState {
        ws_stream,
        identity: openai_websocket_prewarm::prewarm_identity(
            &prewarm_test_credentials(),
            None,
            None,
        ),
        cache_key: None,
        last_response_id: "resp_previous".into(),
        connected_at,
        last_activity_at: connected_at - Duration::from_secs(20),
        last_response_completed_at: connected_at,
        message_count: 1,
        last_input_item_count: 0,
        last_response_output: Vec::new(),
        last_input_item_hashes: vec![],
    })));
    let keepalive = spawn_persistent_ws_keepalive_with_interval(
        Arc::downgrade(&persistent),
        connected_at,
        "fixture".to_string(),
        Duration::from_millis(1),
    );
    tokio::time::timeout(Duration::from_secs(1), ping_rx)
        .await
        .unwrap()
        .unwrap();
    keepalive.abort();
    assert!(matches!(keepalive.await, Err(error) if error.is_cancelled()));
    assert!(
        persistent.lock().await.is_none(),
        "aborted ping round trip must not leave a reusable socket"
    );
    server.abort();
}

#[tokio::test]
async fn persistent_cancellation_waiting_lock_preserves_current_owner() {
    let _env_lock = jcode_base::storage::lock_test_env();
    let (state, server) = test_persistent_ws_state().await;
    let provider = prewarm_test_provider().await;
    provider.set_model("gpt-5.6-sol").unwrap();
    provider.set_transport("websocket").unwrap();
    jcode_base::provider::populate_account_models_for_scope(
        &provider.catalog_scope(),
        vec!["gpt-5.6-sol".to_string()],
    );
    let mut owner = provider.persistent_ws.lock().await;
    *owner = Some(state);
    let stream = provider
        .complete(&[ChatMessage::user("fixture")], &[], "fixture", None)
        .await
        .unwrap();
    tokio::task::yield_now().await;
    assert!(Arc::strong_count(&provider.persistent_ws) >= 2);
    drop(stream);
    tokio::time::timeout(Duration::from_secs(1), async {
        while Arc::strong_count(&provider.persistent_ws) > 1 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("cancelled producer must stop even while another turn owns the mutex");
    assert_eq!(owner.as_ref().unwrap().last_response_id, "resp_test");
    server.abort();
}

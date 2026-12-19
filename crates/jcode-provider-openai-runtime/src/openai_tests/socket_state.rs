// Purpose: Check input counts, idle health checks, ping replies, socket resets and concurrent tier changes.
// Invariants: Response age advances despite recent pings. A model or transport change must discard stale socket state.
// Outbound module/file tree:
// crates/jcode-provider-openai-runtime/src/openai_tests/socket_state.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/provider/models/model_catalog_state.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_provider_impl/provider.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/ws_idle_policy.rs
// ├── crates/jcode-provider-openai-runtime/src/ws_input.rs
// ├── crates/jcode-provider-openai-runtime/src/ws_keepalive.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]

#[test]
fn test_summarize_ws_input_counts_tool_outputs() {
    let items = vec![
        serde_json::json!({
            "type": "message",
            "role": "user",
            "content": [{"type": "input_text", "text": "hello"}]
        }),
        serde_json::json!({
            "type": "function_call",
            "call_id": "call_1",
            "name": "bash",
            "arguments": "{}"
        }),
        serde_json::json!({
            "type": "function_call_output",
            "call_id": "call_1",
            "output": "ok"
        }),
        serde_json::json!({"type": "unknown"}),
    ];

    assert_eq!(
        summarize_ws_input(&items),
        WsInputStats {
            total_items: 4,
            message_items: 1,
            function_call_items: 1,
            function_call_output_items: 1,
            other_items: 1,
        }
    );
}

#[test]
fn test_persistent_ws_idle_policy_thresholds() {
    assert!(!persistent_ws_idle_needs_healthcheck(Duration::from_secs(
        5
    )));
    assert!(persistent_ws_idle_needs_healthcheck(Duration::from_secs(
        WEBSOCKET_PERSISTENT_HEALTHCHECK_IDLE_SECS
    )));

    // Default idle-reconnect window: reuse below threshold, reconnect at/above it.
    let default = WEBSOCKET_PERSISTENT_IDLE_RECONNECT_SECS_DEFAULT;
    assert!(!idle_requires_reconnect_with(
        Some(default),
        Duration::from_secs(default - 1)
    ));
    assert!(idle_requires_reconnect_with(
        Some(default),
        Duration::from_secs(default)
    ));

    // Disabled (None / env=0): never force a reconnect on idle alone.
    assert!(!idle_requires_reconnect_with(
        None,
        Duration::from_secs(u32::MAX as u64)
    ));
}

#[tokio::test]
async fn persistent_ws_response_idle_expiry_ignores_recent_ping_activity() {
    let (mut state, server) = test_persistent_ws_state().await;
    state.last_activity_at = Instant::now();
    state.last_response_completed_at =
        Instant::now() - Duration::from_secs(WEBSOCKET_PERSISTENT_IDLE_RECONNECT_SECS_DEFAULT);

    let outcome = ensure_persistent_ws_is_healthy(&mut state, false)
        .await
        .expect("idle policy should not require websocket I/O");
    assert!(matches!(
        outcome,
        PersistentWsHealth::Reconnect {
            reset_reason: "idle_reconnect",
            ..
        }
    ));
    server.abort();
}

#[tokio::test]
async fn persistent_ws_background_keepalive_round_trips_and_answers_server_ping() {
    let (mut state, server, ping_notify, pong_notify) =
        test_persistent_ws_state_with_ping_notify().await;
    state.last_activity_at =
        Instant::now() - Duration::from_secs(WEBSOCKET_PERSISTENT_HEALTHCHECK_IDLE_SECS + 1);
    let connection_started_at = state.connected_at;
    let persistent_ws = Arc::new(Mutex::new(Some(state)));

    let keepalive = spawn_persistent_ws_keepalive_with_interval(
        Arc::downgrade(&persistent_ws),
        connection_started_at,
        "gpt-test".to_string(),
        Duration::from_millis(5),
    );

    tokio::time::timeout(Duration::from_secs(1), ping_notify.notified())
        .await
        .expect("background keepalive should send a ping");
    tokio::time::timeout(Duration::from_secs(1), pong_notify.notified())
        .await
        .expect("background keepalive should answer a server ping");
    keepalive.abort();

    let mut guard = persistent_ws.lock().await;
    let state = guard.as_mut().expect("keepalive should retain the socket");
    assert!(
        !persistent_ws_idle_needs_healthcheck(state.last_activity_at.elapsed()),
        "successful background round trip should refresh socket activity"
    );
    drop(guard);

    *persistent_ws.lock().await = None;
    server.abort();
}

#[tokio::test]
#[allow(
    clippy::await_holding_lock,
    reason = "test intentionally serializes process-wide active OpenAI account model cache across async websocket state setup"
)]
async fn test_set_model_clears_persistent_ws_state() {
    let _guard = jcode_base::storage::lock_test_env();
    jcode_base::auth::codex::set_active_account_override(Some(
        "openai-set-model-clears-ws".to_string(),
    ));
    let provider = OpenAIProvider::new(CodexCredentials {
        access_token: "test".to_string(),
        refresh_token: String::new(),
        id_token: None,
        account_id: None,
        expires_at: None,
    });
    jcode_base::provider::populate_account_models_for_scope(
        &provider.catalog_scope(),
        vec!["gpt-5.3-codex".to_string()],
    );
    let (state, server) = test_persistent_ws_state().await;
    *provider.persistent_ws.lock().await = Some(state);

    provider.set_model("gpt-5.3-codex").expect("set model");

    assert!(
        provider.persistent_ws.lock().await.is_none(),
        "changing models should reset the persistent websocket chain"
    );
    server.abort();
    jcode_base::auth::codex::set_active_account_override(None);
}

#[tokio::test]
// The test-env lock is intentionally held across awaits to serialize
// process-global env access with other tests (see comment below).
#[allow(clippy::await_holding_lock)]
async fn test_switching_to_https_clears_persistent_ws_state() {
    // Serialize with the tests that set JCODE_OPENAI_MODEL via EnvVarGuard:
    // provider construction reads that process-global env var, so an
    // unsynchronized overlap can construct this provider pinned to the
    // browser-only web model and fail the HTTPS transport switch below.
    let _guard = jcode_base::storage::lock_test_env();
    let provider = OpenAIProvider::new(CodexCredentials {
        access_token: "test".to_string(),
        refresh_token: String::new(),
        id_token: None,
        account_id: None,
        expires_at: None,
    });
    let (state, server) = test_persistent_ws_state().await;
    *provider.persistent_ws.lock().await = Some(state);

    provider
        .set_transport("https")
        .expect("switch transport to https");

    assert!(
        provider.persistent_ws.lock().await.is_none(),
        "switching to HTTPS should drop the websocket continuation chain"
    );
    server.abort();
}

#[test]
fn test_service_tier_can_be_changed_while_a_request_snapshot_is_held() {
    let provider = Arc::new(OpenAIProvider::new(CodexCredentials {
        access_token: "test".to_string(),
        refresh_token: String::new(),
        id_token: None,
        account_id: None,
        expires_at: None,
    }));

    let read_guard = provider
        .service_tier
        .read()
        .expect("service tier read lock should be available");

    let (tx, rx) = std::sync::mpsc::channel();
    let provider_for_write = Arc::clone(&provider);
    let handle = std::thread::spawn(move || {
        let result = provider_for_write.set_service_tier("priority");
        tx.send(result).expect("send result from setter thread");
    });

    std::thread::sleep(Duration::from_millis(20));
    assert!(
        rx.try_recv().is_err(),
        "writer should wait for the in-flight snapshot to finish"
    );

    drop(read_guard);

    rx.recv()
        .expect("receive service tier setter result")
        .expect("service tier update should succeed once read lock is released");
    handle.join().expect("join setter thread");

    assert_eq!(provider.service_tier(), Some("priority".to_string()));
}

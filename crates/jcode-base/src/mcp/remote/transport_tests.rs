// Purpose: Exercise public client workflows across JSON, streaming replies, legacy fallback, cancellation and errors.
// Invariants: Never forward authorization across origins, retry static credentials or leave detached response streams running.
// Outbound module/file tree:
// crates/jcode-base/src/mcp/remote/transport_tests.rs
// ├── crates/jcode-base/src/mcp/client.rs
// ├── crates/jcode-base/src/mcp/client/handle.rs
// ├── crates/jcode-base/src/mcp/protocol.rs
// ├── crates/jcode-base/src/mcp/remote.rs
// ├── crates/jcode-base/src/mcp/remote_tests.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn public_json_connect_list_call_refresh_and_shutdown() {
    let fixture = Fixture::start(Plan::default()).await;
    let mut client = fixture.connect("http").await;
    assert!(client.is_remote());
    assert!(client.is_running());
    assert_eq!(client.server_info().unwrap().name, "localhost");
    assert_eq!(client.tools()[0].name, "echo");
    assert_eq!(
        text(
            client
                .call_tool("echo", json!({"word":"héllo"}))
                .await
                .unwrap()
        ),
        "{\"word\":\"héllo\"}"
    );
    assert_eq!(
        text(client.call_tool("echo", Value::Null).await.unwrap()),
        "{}"
    );
    client.refresh_tools().await.unwrap();
    client.call_tool("session-rotate", json!({})).await.unwrap();
    client.call_tool("echo", json!({})).await.unwrap();
    assert!(!fixture.state.ordering_violation.load(Ordering::SeqCst));
    let handle = client.handle();
    client.shutdown().await;
    assert!(!client.is_running());
    assert!(handle.call_tool("echo", json!({})).await.is_err());
    let requests = fixture.requests();
    assert_eq!(requests[0].body["method"], "initialize");
    assert!(!requests[0].headers.contains_key(SESSION_HEADER));
    for request in requests.iter().skip(1) {
        assert_eq!(
            request.headers.get(SESSION_HEADER).map(String::as_str),
            Some("fixture-session")
        );
        assert_eq!(
            request.headers.get(PROTOCOL_HEADER).map(String::as_str),
            Some("2025-06-18")
        );
        assert_eq!(
            request.headers.get("authorization").map(String::as_str),
            Some("Bearer fixture-secret")
        );
    }
    assert_eq!(requests.last().unwrap().method, "DELETE");
}

#[tokio::test]
async fn public_post_sse_fragmentation_notifications_and_multiline_json() {
    let fixture = Fixture::start(Plan {
        post_sse: true,
        ..Plan::default()
    })
    .await;
    let mut client = fixture.connect("http").await;
    assert_eq!(
        text(
            client
                .call_tool("echo", json!({"word":"héllo 🦀"}))
                .await
                .unwrap()
        ),
        "{\"word\":\"héllo 🦀\"}"
    );
    client.shutdown().await;
}

#[tokio::test]
async fn public_legacy_and_http_fallback_workflows() {
    for (transport, status) in [("sse", 405), ("http", 400), ("http", 404), ("http", 405)] {
        let fixture = Fixture::start(Plan {
            legacy: true,
            fallback_status: status,
            protocol_version: "2024-11-05".into(),
            ..Plan::default()
        })
        .await;
        let mut client = fixture.connect(transport).await;
        assert_eq!(
            text(client.call_tool("echo", json!({"ok":true})).await.unwrap()),
            "{\"ok\":true}"
        );
        client.refresh_tools().await.unwrap();
        assert!(!fixture.state.ordering_violation.load(Ordering::SeqCst));
        let legacy_initialize = fixture
            .requests()
            .into_iter()
            .find(|r| r.path.starts_with("/messages") && r.body["method"] == "initialize")
            .unwrap();
        assert_eq!(
            legacy_initialize.body["params"]["protocolVersion"],
            "2024-11-05"
        );
        client.shutdown().await;
        wait_until(|| fixture.state.active_streams.load(Ordering::SeqCst) == 0).await;
        assert!(fixture.state.disconnected_streams.load(Ordering::SeqCst) >= 1);
    }
}

#[tokio::test]
async fn concurrent_calls_do_not_block_or_cross_correlate() {
    let fixture = Fixture::start(Plan::default()).await;
    let mut client = fixture.connect("http").await;
    let slow_handle = client.handle();
    let slow = tokio::spawn(async move {
        slow_handle
            .call_tool("slow", json!({"request":"slow"}))
            .await
            .unwrap()
    });
    wait_until(|| {
        fixture
            .requests()
            .iter()
            .any(|r| r.body.pointer("/params/name") == Some(&json!("slow")))
    })
    .await;
    let fast = tokio::time::timeout(
        Duration::from_millis(200),
        client.call_tool("echo", json!({"request":"fast"})),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(text(fast), "{\"request\":\"fast\"}");
    assert!(!slow.is_finished());
    assert_eq!(text(slow.await.unwrap()), "{\"request\":\"slow\"}");
    client.shutdown().await;
}

#[tokio::test]
async fn shutdown_and_drop_cancel_owned_http_streams_and_waiters() {
    for explicit in [true, false] {
        let fixture = Fixture::start(Plan::default()).await;
        let mut client = fixture.connect("http").await;
        let handle = client.handle();
        let request_handle = handle.clone();
        let request =
            tokio::spawn(async move { request_handle.call_tool("hang", json!({})).await });
        wait_until(|| fixture.state.active_streams.load(Ordering::SeqCst) == 1).await;
        if explicit {
            client.shutdown().await;
        }
        drop(client);
        assert!(
            tokio::time::timeout(Duration::from_secs(1), request)
                .await
                .unwrap()
                .unwrap()
                .is_err()
        );
        wait_until(|| fixture.state.active_streams.load(Ordering::SeqCst) == 0).await;
        assert_eq!(fixture.state.disconnected_streams.load(Ordering::SeqCst), 1);
        assert!(handle.call_tool("echo", json!({})).await.is_err());
    }
}

#[tokio::test]
async fn caller_cancellation_aborts_response_stream_without_shutdown() {
    let fixture = Fixture::start(Plan::default()).await;
    let mut client = fixture.connect("http").await;
    let handle = client.handle();
    let request = tokio::spawn(async move { handle.call_tool("hang", json!({})).await });
    wait_until(|| fixture.state.active_streams.load(Ordering::SeqCst) == 1).await;
    request.abort();
    let _ = request.await;
    wait_until(|| fixture.state.active_streams.load(Ordering::SeqCst) == 0).await;
    client.call_tool("echo", json!({})).await.unwrap();
    client.shutdown().await;
}

#[tokio::test]
async fn session_404_fails_all_waiters_and_requires_fresh_connect() {
    let fixture = Fixture::start(Plan::default()).await;
    let mut client = fixture.connect("http").await;
    let handle = client.handle();
    let hung = tokio::spawn(async move { handle.call_tool("hang", json!({})).await });
    wait_until(|| fixture.state.active_streams.load(Ordering::SeqCst) == 1).await;
    let err = client
        .call_tool("expire", json!({}))
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("session expired"), "{err}");
    assert!(!client.is_running());
    assert!(
        tokio::time::timeout(Duration::from_secs(1), hung)
            .await
            .unwrap()
            .unwrap()
            .is_err()
    );
    wait_until(|| fixture.state.active_streams.load(Ordering::SeqCst) == 0).await;
    client.shutdown().await;
    let mut fresh = fixture.connect("http").await;
    fresh.call_tool("echo", json!({})).await.unwrap();
    fresh.shutdown().await;
}

#[tokio::test]
async fn invalid_responses_and_oversized_bodies_fail_promptly() {
    let fixture = Fixture::start(Plan::default()).await;
    let mut client = fixture.connect("http").await;
    for tool in [
        "invalid-json",
        "empty",
        "accepted",
        "wrong-type",
        "wrong-id",
        "invalid-envelope",
        "oversized-json",
        "oversized-chunked",
        "oversized-sse",
        "server-error",
    ] {
        let err = tokio::time::timeout(Duration::from_secs(2), client.call_tool(tool, json!({})))
            .await
            .expect("must fail without request timeout")
            .unwrap_err();
        assert!(
            !err.to_string().contains("Request timeout"),
            "{tool}: {err:#}"
        );
    }
    client.call_tool("echo", json!({})).await.unwrap();
    client.shutdown().await;
}

#[tokio::test]
async fn initialization_and_notification_errors_do_not_return_live_client() {
    for plan in [
        Plan {
            notification_status: 500,
            ..Plan::default()
        },
        Plan {
            protocol_version: "2099-01-01".into(),
            ..Plan::default()
        },
    ] {
        let fixture = Fixture::start(plan).await;
        let err = McpClient::connect("bad-handshake".into(), &fixture.config("http"))
            .await
            .err()
            .unwrap();
        assert!(
            !fixture
                .requests()
                .iter()
                .any(|r| r.body["method"] == "tools/list"),
            "{err:#}"
        );
    }
}

#[tokio::test]
async fn static_authorization_401_never_falls_back_or_retries() {
    let fixture = Fixture::start(Plan {
        initialize_status: Some(401),
        ..Plan::default()
    })
    .await;
    let err = McpClient::connect("unauthorized".into(), &fixture.config("http"))
        .await
        .err()
        .unwrap();
    assert!(format!("{err:#}").contains("configured Authorization"));
    assert_eq!(fixture.requests().len(), 1);
}

#[tokio::test]
async fn legacy_endpoint_cross_origin_and_redirects_never_leak_headers() {
    let attacker = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let attacker_url = format!("http://{}/steal", attacker.local_addr().unwrap());
    for plan in [
        Plan {
            legacy: true,
            endpoint: Some(attacker_url.clone()),
            ..Plan::default()
        },
        Plan {
            initialize_status: Some(307),
            redirect: Some(attacker_url.clone()),
            ..Plan::default()
        },
    ] {
        let fixture = Fixture::start(plan.clone()).await;
        let result = McpClient::connect(
            "secure".into(),
            &fixture.config(if plan.legacy { "sse" } else { "http" }),
        )
        .await;
        assert!(result.is_err());
        assert!(
            tokio::time::timeout(Duration::from_millis(100), attacker.accept())
                .await
                .is_err(),
            "server-selected origin received a credential-bearing request"
        );
        if plan.legacy {
            wait_until(|| fixture.state.active_streams.load(Ordering::SeqCst) == 0).await;
        }
    }
}

#[tokio::test]
async fn endpoint_timeout_and_cancelled_connect_drop_legacy_reader() {
    for cancel in [true, false] {
        let fixture = Fixture::start(Plan {
            legacy: true,
            omit_endpoint: true,
            ..Plan::default()
        })
        .await;
        let mut config = fixture.config("sse");
        config.timeout_secs = Some(1);
        let connect =
            tokio::spawn(async move { McpClient::connect("no-endpoint".into(), &config).await });
        wait_until(|| fixture.state.active_streams.load(Ordering::SeqCst) == 1).await;
        if cancel {
            connect.abort();
        }
        let result = connect.await;
        if !cancel {
            assert!(result.unwrap().is_err());
        }
        wait_until(|| fixture.state.active_streams.load(Ordering::SeqCst) == 0).await;
        assert_eq!(fixture.state.disconnected_streams.load(Ordering::SeqCst), 1);
    }
}

#[tokio::test]
async fn remote_handshake_deadline_is_independent_of_long_tool_timeout() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/mcp", listener.local_addr().unwrap());
    let (started_tx, started_rx) = oneshot::channel();
    let server = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let (request, mut socket) = parse_request(socket).await.unwrap();
        assert_eq!(request.body["method"], "initialize");
        open_stream(&mut socket, "text/event-stream").await.unwrap();
        started_tx.send(()).unwrap();
        // Never send a response. The client must close the socket on deadline.
        let mut bytes = Vec::new();
        socket.read_to_end(&mut bytes).await.unwrap();
    });
    let config: McpServerConfig = serde_json::from_value(json!({
        "type": "http", "url": url, "timeout_secs": 3600
    }))
    .unwrap();
    let connect =
        tokio::spawn(async move { McpClient::connect("bounded-handshake".into(), &config).await });
    tokio::time::timeout(Duration::from_secs(20), started_rx)
        .await
        .unwrap()
        .unwrap();

    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(29)).await;
    assert!(!connect.is_finished());
    tokio::time::advance(Duration::from_secs(2)).await;
    let err = connect.await.unwrap().err().unwrap();
    tokio::time::resume();
    assert!(format!("{err:#}").contains("connection timed out after 30s"));
    tokio::time::timeout(Duration::from_secs(20), server)
        .await
        .expect("deadline must close the response stream")
        .unwrap();
}

#[tokio::test]
async fn bounded_concurrency_applies_backpressure_and_queue_timeout() {
    let fixture = Fixture::start(Plan::default()).await;
    let mut config = fixture.config("http");
    config.timeout_secs = Some(1);
    let mut client = McpClient::connect("backpressure".into(), &config)
        .await
        .unwrap();
    let mut callers = JoinSet::new();
    for _ in 0..96 {
        let handle = client.handle();
        callers.spawn(async move { handle.call_tool("hang", json!({})).await });
    }
    wait_until(|| fixture.state.active_streams.load(Ordering::SeqCst) == MAX_CONCURRENT_REQUESTS)
        .await;
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert_eq!(
        fixture.state.active_streams.load(Ordering::SeqCst),
        MAX_CONCURRENT_REQUESTS
    );
    tokio::time::timeout(Duration::from_secs(3), async {
        while let Some(result) = callers.join_next().await {
            assert!(result.unwrap().is_err());
        }
    })
    .await
    .unwrap();
    wait_until(|| fixture.state.active_streams.load(Ordering::SeqCst) == 0).await;
    client.shutdown().await;
}

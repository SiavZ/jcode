// Purpose: Recover interrupted streams by looking up the original gateway receipt.
// Invariants: Retry the lookup alone and stop on mismatched identity or explicit cancellation.
// Outbound module/file tree:
// crates/jcode-app-core/src/serverless_client/handoff/lookup_tests.rs
// ├── crates/jcode-app-core/src/serverless_client/completion.rs
// ├── crates/jcode-app-core/src/serverless_client/handoff.rs
// ├── crates/jcode-app-core/src/serverless_client/handoff_tests.rs
// ├── crates/jcode-app-core/src/turn_cancel_registry.rs
// ├── crates/jcode-provider-core/src/recovery.rs
// ├── crates/jcode-serverless/src/auth_proxy.rs
// ├── crates/jcode-serverless/src/gateway.rs
// ├── crates/jcode-serverless/src/lib.rs
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn broken_stream_recovers_only_matching_reply_without_reposting() {
    for matching in [true, false] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let gateway = format!("http://{}", listener.local_addr().unwrap());
        let server = async {
            let id = sever_stream(&listener, "delivery").await;
            for pending in [true, false] {
                let mut socket = next_lookup(&listener, "delivery", &id).await;
                if pending {
                    socket.get_mut().write_all(b"HTTP/1.1 202 Accepted\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}").await.unwrap();
                } else {
                    let result = json!({"session_id":"delivery", "turn_id": if matching {id.as_str()} else {"other"}, "response":"hello"});
                    reply(&mut socket, "application/json", &result.to_string()).await;
                }
            }
        };
        let ((), result) = tokio::time::timeout(Duration::from_secs(180), async {
            tokio::join!(
                server,
                send_turn(&gateway, "delivery", "grant", "anthropic", "hello")
            )
        })
        .await
        .unwrap();
        if matching {
            assert_eq!(result.unwrap(), "hello");
        } else {
            assert_unknown(result.unwrap_err());
        }
    }
}

#[tokio::test]
async fn explicit_stop_wakes_pending_receipt_get_and_cancels_once() {
    use jcode_provider_core::recovery::{TurnStop, turn_stop};
    for (session, response) in [
        ("lookup-headers", ""),
        (
            "lookup-body",
            "HTTP/1.1 200 OK\r\nContent-Length: 999\r\n\r\n{",
        ),
        (
            "lookup-delay",
            "HTTP/1.1 202 Accepted\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}",
        ),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = async {
            let id = sever_stream(&listener, session).await;
            let mut lookup = next_lookup(&listener, session, &id).await;
            lookup
                .get_mut()
                .write_all(response.as_bytes())
                .await
                .unwrap();
            tokio::time::sleep(Duration::from_millis(20)).await;
            // A frozen clock moves only when everybody waits for a timer, such
            // as the polling backoff or the HTTP timeout.
            tokio::time::pause();
            let stopped = tokio::time::Instant::now();
            crate::turn_cancel_registry::remote::fire(session);
            crate::turn_cancel_registry::remote::fire(session);
            let (mut cancel, headers) = next_request(&listener).await;
            assert!(
                headers.starts_with(&format!("POST /v1/sessions/{session}/turns/{id}/cancel "))
            );
            assert_eq!(header(&headers, GRANT_HEADER), "grant");
            reply(&mut cancel, "application/json", "{}").await;
            // Keep a stalled GET open until the client has observed Stop.
            (lookup, stopped)
        };
        let client = async {
            let result = send_turn(&url, session, "grant", "anthropic", "hello").await;
            let ended = tokio::time::Instant::now();
            tokio::time::resume();
            (result, ended)
        };
        let ((_held, stopped), (result, ended)) =
            tokio::time::timeout(Duration::from_secs(180), async {
                tokio::join!(server, client)
            })
            .await
            .expect("Stop did not end the lookup");
        assert!(
            ended - stopped < Duration::from_secs(1),
            "Stop waited for polling backoff or HTTP timeout: {session}"
        );
        let error = result.unwrap_err();
        assert_eq!(turn_stop(&format!("{error:#}")), Some(TurnStop::Cancelled));
        assert!(
            tokio::time::timeout(Duration::from_millis(40), listener.accept())
                .await
                .is_err()
        );
    }
}

#[tokio::test]
async fn severed_result_body_retries_only_the_get_and_preserves_the_serving_account() {
    let session = "receipt-body-retry";
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = async {
        let id = sever_stream(&listener, session).await;
        let mut first = next_lookup(&listener, session, &id).await;
        first
            .get_mut()
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 999\r\n\r\n{")
            .await
            .unwrap();
        drop(first);
        let mut second = next_lookup(&listener, session, &id).await;
        let body = json!({"session_id":session, "turn_id":id, "response":"hello", "served_account":"work", "served_model":"claude-actual", "response_usage":{"input_tokens":0,"cache_creation_input_tokens":20,"input_includes_cache":false}});
        reply(&mut second, "application/json", &body.to_string()).await;
    };
    let ((), result) = tokio::time::timeout(Duration::from_secs(180), async {
        tokio::join!(
            server,
            send_turn_detailed(&url, session, "grant", "anthropic", "hello", None, None)
        )
    })
    .await
    .unwrap();
    let result = result.unwrap();
    assert_eq!(result.response, "hello");
    assert_eq!(result.served_account.as_deref(), Some("work"));
    assert_eq!(result.served_model.as_deref(), Some("claude-actual"));
    assert_eq!(
        result.native_usage("anthropic"),
        Some(ResponseUsage {
            input_tokens: Some(0),
            cache_creation_input_tokens: Some(20),
            input_includes_cache: Some(false),
            ..Default::default()
        })
    );
}

#[tokio::test]
async fn unverifiable_receipts_end_lookup_without_another_request() {
    let session = "invalid-receipt";
    for template in [
        r#"{"session_id":"other","turn_id":"ID","response":"wrong session"}"#,
        r#"{"session_id":"invalid-receipt","turn_id":"ID","response":"one","response":"two"}"#,
        r#"{"session_id":"invalid-receipt","turn_id":"ID","response":"ok","served_model":"one","served_model":"two"}"#,
        r#"{"session_id":"invalid-receipt","turn_id":"ID","response":"one","handoff":"ID"}"#,
        r#"{"session_id":"invalid-receipt","turn_id":"ID","response":"one","response_usage":{"output_tokens":1,"output_tokens":2}}"#,
        r#"{"session_id":"invalid-receipt","turn_id":"ID","response":"one","response_usage":{"api_cost_usd":0}}"#,
        r#"{"session_id":"invalid-receipt","turn_id":"ID","response":"one","response_usage":[1,2,3,4,true]}"#,
        r#"{"session_id":"invalid-receipt","turn_id":"ID","response":"one","response_usage":{},"response_usage":{}}"#,
        r#"["invalid-receipt","ID","array",null]"#,
        r#"{"handoff":"ID"}"#,
        "not JSON",
        "404",
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = async {
            let id = sever_stream(&listener, session).await;
            let mut lookup = next_lookup(&listener, session, &id).await;
            if template == "404" {
                lookup
                    .get_mut()
                    .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n")
                    .await
                    .unwrap();
            } else {
                reply(
                    &mut lookup,
                    "application/json",
                    &template.replace("ID", &id),
                )
                .await;
            }
        };
        let ((), result) = tokio::time::timeout(Duration::from_secs(180), async {
            tokio::join!(
                server,
                send_turn(&url, session, "grant", "anthropic", "hello")
            )
        })
        .await
        .expect("invalid receipt led to a retry");
        let error = result.unwrap_err();
        assert!(!format!("{error:#}").contains("/v1/sessions/"));
        assert_unknown(error);
    }
}

#[tokio::test]
async fn lost_terminal_frame_recovers_from_real_gateway_transcript() {
    use jcode_serverless::auth_proxy::TenantGrantSigner;
    use jcode_serverless::gateway::{GatewayHandlers, ServerlessGateway, TurnResult};
    use jcode_serverless::{SecretString, TenantId};
    use std::sync::Arc;
    let root = tempfile::tempdir().unwrap();
    let signer = TenantGrantSigner::new(SecretString::new("recovery-test"));
    let grant = signer.issue(
        &TenantId::remote("recovery-tenant").unwrap(),
        "anthropic",
        600,
    );
    let gateway = ServerlessGateway::start_with_handlers(
        "127.0.0.1:0".parse().unwrap(),
        root.path().to_owned(),
        "http://127.0.0.1:1".into(),
        signer,
        GatewayHandlers {
            turn_executor: Some(Arc::new(|_, _, _| {
                Box::pin(async {
                    Ok(TurnResult {
                        response: "persisted answer".into(),
                        served_account: Some("claude:work".into()),
                        context: None,
                        usage: None,
                    })
                })
            })),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let proxy = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", proxy.local_addr().unwrap());
    let sever = async {
        let (mut downstream, headers) = next_request(&proxy).await;
        let mut body = vec![0; header(&headers, "content-length").parse().unwrap()];
        downstream.read_exact(&mut body).await.unwrap();
        let mut upstream = TcpStream::connect(gateway.addr()).await.unwrap();
        upstream.write_all(headers.as_bytes()).await.unwrap();
        upstream.write_all(&body).await.unwrap();
        let mut wire = String::new();
        upstream.read_to_string(&mut wire).await.unwrap();
        let (head, events) = wire.split_once("\r\n\r\n").unwrap();
        assert!(events.contains("persisted answer"), "{events}");
        // Cut the terminal event mid-JSON after the server has committed the turn.
        downstream
            .get_mut()
            .write_all(format!("{head}\r\n\r\ndata: {{\"ty").as_bytes())
            .await
            .unwrap();
        drop(downstream);
        let (mut lookup, _) = proxy.accept().await.unwrap();
        let mut method = [0; 4];
        lookup.read_exact(&mut method).await.unwrap();
        assert_eq!(&method, b"GET ");
        let mut upstream = TcpStream::connect(gateway.addr()).await.unwrap();
        upstream.write_all(&method).await.unwrap();
        tokio::io::copy_bidirectional(&mut lookup, &mut upstream)
            .await
            .unwrap();
    };
    let ((), result) = tokio::time::timeout(Duration::from_secs(180), async {
        tokio::join!(
            sever,
            send_turn(
                &url,
                "recover-lost-end",
                grant.expose(),
                "anthropic",
                "hello"
            )
        )
    })
    .await
    .unwrap();
    assert_eq!(result.unwrap(), "persisted answer");
}

// Purpose: Run gateway tools against attached workers and check independent tenant routing.
// Invariants: Reject ambiguous post-dispatch disconnects and exclude host-only tools.
// Outbound module/file tree:
// crates/jcode-app-core/src/serverless_reverse_worker_tests.rs
// ├── crates/jcode-app-core/src/serverless_runtime.rs
// ├── crates/jcode-app-core/src/serverless_runtime/rolling_handoff_tests.rs
// ├── crates/jcode-app-core/src/tool/remote_exec.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-core/src/recovery.rs
// ├── crates/jcode-serverless/src/auth_proxy.rs
// ├── external: anyhow [test]
// ├── external: reqwest [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// ├── external: tokio [test]
// └── external: uuid [test]
use super::*;

/// Mock provider that on turn 1 invokes `write` to create `marker.txt`,
/// and on turn 2 echoes the tool result back as the assistant's reply.
#[derive(Default)]
struct WriteToolProvider {
    calls: AtomicUsize,
    first_tool: Option<Arc<tokio::sync::Barrier>>,
}

#[async_trait]
impl Provider for WriteToolProvider {
    async fn complete(
        &self,
        messages: &[Message],
        _tools: &[ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<EventStream> {
        let step = self.calls.fetch_add(1, Ordering::SeqCst);
        let events: Vec<Result<StreamEvent>> = if step == 0 {
            if let Some(gate) = &self.first_tool {
                gate.wait().await; // The turn has been admitted.
                gate.wait().await; // The old gateway is draining.
            }
            vec![
                Ok(StreamEvent::ToolUseStart {
                    id: "call_write_1".to_string(),
                    name: "write".to_string(),
                }),
                Ok(StreamEvent::ToolInputDelta(
                    serde_json::json!({
                        "file_path": "marker.txt",
                        "content": "hello from reverse worker"
                    })
                    .to_string(),
                )),
                Ok(StreamEvent::ToolUseEnd),
                Ok(StreamEvent::MessageEnd {
                    stop_reason: Some("tool_use".to_string()),
                }),
            ]
        } else {
            let last_text = format!("done after {} messages", messages.len());
            vec![
                Ok(StreamEvent::TextDelta(last_text)),
                Ok(StreamEvent::MessageEnd {
                    stop_reason: Some("end_turn".to_string()),
                }),
            ]
        };
        Ok(Box::pin(stream::iter(events)))
    }

    fn name(&self) -> &str {
        "mock-serverless"
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(Self {
            calls: AtomicUsize::new(self.calls.load(Ordering::SeqCst)),
            first_tool: self.first_tool.clone(),
        })
    }
}

#[tokio::test]
#[expect(clippy::await_holding_lock, reason = "env lock spans the test")]
async fn gateway_turn_routes_agent_tools_over_reverse_connected_worker() {
    let _env = crate::storage::lock_test_env();
    // Locality needs a named worker; macOS has no /etc/hostname or HOSTNAME.
    let _name = jcode_env::EnvVarGuard::set(remote_exec::ENV_NAME_ENV, "reverse-e2e");
    let storage_dir = tempfile::tempdir().unwrap();
    let local_workspace = tempfile::tempdir().unwrap();
    let signer = TenantGrantSigner::new(SecretString::new("reverse-worker-e2e-key"));
    let tenant = TenantId::remote("tenant-local").unwrap();
    let grant = signer.issue(&tenant, "anthropic", 600);

    let provider_factory: ProviderFactory =
        Arc::new(|_ctx, _provider| Ok(Arc::new(WriteToolProvider::default())));

    let gw = start_agent_gateway(
        "127.0.0.1:0".parse().unwrap(),
        storage_dir.path().to_path_buf(),
        "http://127.0.0.1:8787".to_string(),
        signer,
        provider_factory,
    )
    .await
    .unwrap();

    // 1. Local machine connects outbound to the remote gateway as the exec-worker.
    let gw_addr = gw.addr().to_string();
    let grant_str = grant.expose().to_string();
    let ws_path = local_workspace.path().to_path_buf();
    let client_env = uuid::Uuid::new_v4();
    let worker_task = tokio::spawn(async move {
        let _ = remote_exec::connect_worker_to_gateway_ready(
            &gw_addr,
            "s-reverse",
            &grant_str,
            Some(&ws_path),
            client_env,
            None,
        )
        .await;
    });

    // Wait for the worker to attach. The routing policy reports a scoped
    // session as worker-routed before any worker connects, so
    // has_remote_worker cannot tell an attached worker from none.
    let scoped = scoped_session_id(&tenant, "s-reverse");
    tokio::time::timeout(std::time::Duration::from_secs(120), async {
        while !remote_exec::list_envs(&scoped).iter().any(|e| e.online) {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("reverse worker did not attach");

    // 2. Send a live turn to /v1/sessions/s-reverse/turn.
    let body = serde_json::json!({
        "prompt": "create marker.txt", "provider": "anthropic",
        "context": { "submitting_client_env": client_env.to_string() }
    })
    .to_string();
    let mut sock = TcpStream::connect(gw.addr()).await.unwrap();
    let req = format!(
        "POST /v1/sessions/s-reverse/turn HTTP/1.1\r\nHost: localhost\r\n{}: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        jcode_serverless::auth_proxy::GRANT_HEADER,
        grant.expose(),
        body.len()
    );
    sock.write_all(req.as_bytes()).await.unwrap();
    sock.flush().await.unwrap();
    let mut resp = String::new();
    sock.read_to_string(&mut resp).await.unwrap();

    assert!(
        resp.contains("200 OK"),
        "unexpected gateway response: {resp}"
    );
    assert!(
        resp.contains("done after"),
        "expected agent reply in response: {resp}"
    );

    // 3. Verify the tool actually ran on the local machine's workspace!
    let written = std::fs::read_to_string(local_workspace.path().join("marker.txt")).unwrap();
    assert_eq!(written, "hello from reverse worker");

    // The worker handshake and submitting turn agree. The gateway records the
    // selected worker as local without exposing the tag in the tenant reply.
    assert!(!resp.contains("execution_env_local"));
    let record = std::fs::read_dir(storage_dir.path().join("gateway-session-usage"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let record: serde_json::Value =
        serde_json::from_slice(&std::fs::read(record).unwrap()).unwrap();
    assert_eq!(record["row"]["execution_env_local"], true);

    remote_exec::unregister_session_worker(&scoped).await;
    worker_task.abort();
}

#[tokio::test]
async fn foreground_worker_eof_after_dispatch_is_a_terminal_session_conflict() -> Result<()> {
    use jcode_provider_core::recovery::{TurnStop, turn_stop};
    use tokio::io::{AsyncBufReadExt, BufReader, duplex, split};
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new()?;
    let storage = tempfile::tempdir()?;
    let workspace = tempfile::tempdir()?;
    let tenant = TenantId::remote("foreground-test")?;
    let signer = TenantGrantSigner::new(SecretString::new("foreground-test-key"));
    let grant = signer.issue(&tenant, "anthropic", 600);
    let provider = Arc::new(WriteToolProvider::default());
    let model = provider.clone();
    let gateway = start_agent_gateway(
        "127.0.0.1:0".parse()?,
        storage.path().into(),
        "http://127.0.0.1:1".into(),
        signer,
        Arc::new(move |_, _| Ok(model.clone())),
    )
    .await?;
    let scoped = scoped_session_id(&tenant, "foreground");
    let (local, peer) = duplex(8192);
    let (reader, writer) = split(local);
    remote_exec::attach_session_worker_stream(
        &scoped,
        reader,
        writer,
        Some(workspace.path().into()),
    )
    .await;
    let marker = workspace.path().join("marker.txt");
    let run = async {
        let client = reqwest::Client::builder().no_proxy().build()?;
        let post = client
            .post(format!(
                "http://{}/v1/sessions/foreground/turn",
                gateway.addr()
            ))
            .header(jcode_serverless::auth_proxy::GRANT_HEADER, grant.expose())
            .json(&serde_json::json!({"prompt":"write once", "provider":"anthropic"}))
            .send();
        let worker = async {
            let mut line = String::new();
            let mut socket = BufReader::new(peer);
            socket.read_line(&mut line).await?;
            let frame: serde_json::Value = serde_json::from_str(&line)?;
            assert_eq!(frame["name"], "write");
            // Simulate the worker exiting after a successful side effect but
            // before sending its receipt. The gateway cannot know it succeeded.
            std::fs::write(&marker, frame["input"]["content"].as_str().unwrap())?;
            drop(socket);
            Ok::<_, anyhow::Error>(())
        };
        let (response, dispatched) = tokio::join!(post, worker);
        dispatched?;
        let response = response?;
        assert_eq!(response.status(), 409);
        assert_eq!(turn_stop(&response.text().await?), Some(TurnStop::Unknown));
        assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
        assert_eq!(
            std::fs::read_to_string(&marker)?,
            "hello from reverse worker"
        );
        Ok::<_, anyhow::Error>(())
    };
    let result = tokio::time::timeout(std::time::Duration::from_secs(120), run).await;
    remote_exec::unregister_session_worker(&scoped).await;
    result?
}

#[tokio::test]
async fn multi_tenant_concurrent_reverse_workers_and_turns_are_strictly_isolated() {
    let storage_dir = tempfile::tempdir().unwrap();
    let ws_a = tempfile::tempdir().unwrap();
    let ws_b = tempfile::tempdir().unwrap();
    let signer = TenantGrantSigner::new(SecretString::new("multi-tenant-e2e-key"));
    let tenant_a = TenantId::remote("tenant-alpha").unwrap();
    let tenant_b = TenantId::remote("tenant-beta").unwrap();
    let grant_a = signer.issue(&tenant_a, "anthropic", 600);
    let grant_b = signer.issue(&tenant_b, "anthropic", 600);

    struct TenantTaggedWriteProvider {
        tenant: String,
        calls: AtomicUsize,
    }

    #[async_trait]
    impl Provider for TenantTaggedWriteProvider {
        async fn complete(
            &self,
            _messages: &[Message],
            _tools: &[ToolDefinition],
            _system: &str,
            _resume_session_id: Option<&str>,
        ) -> Result<EventStream> {
            let step = self.calls.fetch_add(1, Ordering::SeqCst);
            let events: Vec<Result<StreamEvent>> = if step == 0 {
                vec![
                    Ok(StreamEvent::ToolUseStart {
                        id: format!("call_{}", self.tenant),
                        name: "write".to_string(),
                    }),
                    Ok(StreamEvent::ToolInputDelta(
                        serde_json::json!({
                            "file_path": "tenant.txt",
                            "content": format!("owned-by-{}", self.tenant)
                        })
                        .to_string(),
                    )),
                    Ok(StreamEvent::ToolUseEnd),
                    Ok(StreamEvent::MessageEnd {
                        stop_reason: Some("tool_use".to_string()),
                    }),
                ]
            } else {
                vec![
                    Ok(StreamEvent::TextDelta(format!("ok-{}", self.tenant))),
                    Ok(StreamEvent::MessageEnd {
                        stop_reason: Some("end_turn".to_string()),
                    }),
                ]
            };
            Ok(Box::pin(stream::iter(events)))
        }

        fn name(&self) -> &str {
            "mock-multi-tenant"
        }

        fn fork(&self) -> Arc<dyn Provider> {
            Arc::new(Self {
                tenant: self.tenant.clone(),
                calls: AtomicUsize::new(self.calls.load(Ordering::SeqCst)),
            })
        }
    }

    let provider_factory: ProviderFactory = Arc::new(|ctx, _provider| {
        Ok(Arc::new(TenantTaggedWriteProvider {
            tenant: ctx.tenant_id().as_key().to_string(),
            calls: AtomicUsize::new(0),
        }))
    });

    let gw = start_agent_gateway(
        "127.0.0.1:0".parse().unwrap(),
        storage_dir.path().to_path_buf(),
        "http://127.0.0.1:8787".to_string(),
        signer,
        provider_factory,
    )
    .await
    .unwrap();

    // Both tenants attach reverse workers using the SAME session ID `s-shared`.
    let gw_addr = gw.addr().to_string();
    let ga = grant_a.expose().to_string();
    let gb = grant_b.expose().to_string();
    let pa = ws_a.path().to_path_buf();
    let pb = ws_b.path().to_path_buf();
    let wa = tokio::spawn({
        let gw_addr = gw_addr.clone();
        async move {
            let _ =
                remote_exec::connect_worker_to_gateway(&gw_addr, "s-shared", &ga, Some(&pa)).await;
        }
    });
    let wb = tokio::spawn(async move {
        let _ = remote_exec::connect_worker_to_gateway(&gw_addr, "s-shared", &gb, Some(&pb)).await;
    });

    let scoped_a = scoped_session_id(&tenant_a, "s-shared");
    let scoped_b = scoped_session_id(&tenant_b, "s-shared");
    // Both workers must be attached before either turn runs (see the
    // single-tenant test for why has_remote_worker is not enough).
    let online = |scoped: &str| remote_exec::list_envs(scoped).iter().any(|e| e.online);
    tokio::time::timeout(std::time::Duration::from_secs(120), async {
        while !(online(&scoped_a) && online(&scoped_b)) {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("both reverse workers attach");

    async fn post_turn(addr: SocketAddr, grant: &str, body: &str) -> String {
        let mut sock = TcpStream::connect(addr).await.unwrap();
        let req = format!(
            "POST /v1/sessions/s-shared/turn HTTP/1.1\r\nHost: localhost\r\n{}: {grant}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            jcode_serverless::auth_proxy::GRANT_HEADER,
            body.len()
        );
        sock.write_all(req.as_bytes()).await.unwrap();
        sock.flush().await.unwrap();
        let mut resp = String::new();
        sock.read_to_string(&mut resp).await.unwrap();
        resp
    }

    let (resp_a, resp_b) = tokio::join!(
        post_turn(
            gw.addr(),
            grant_a.expose(),
            r#"{"prompt":"write A","provider":"anthropic"}"#,
        ),
        post_turn(
            gw.addr(),
            grant_b.expose(),
            r#"{"prompt":"write B","provider":"anthropic"}"#,
        ),
    );

    assert!(
        resp_a.contains("200 OK") && resp_a.contains("ok-tenant-alpha"),
        "{resp_a}"
    );
    assert!(!resp_a.contains("tenant-beta"), "{resp_a}");
    assert!(
        resp_b.contains("200 OK") && resp_b.contains("ok-tenant-beta"),
        "{resp_b}"
    );
    assert!(!resp_b.contains("tenant-alpha"), "{resp_b}");

    assert_eq!(
        std::fs::read_to_string(ws_a.path().join("tenant.txt")).unwrap(),
        "owned-by-tenant-alpha"
    );
    assert_eq!(
        std::fs::read_to_string(ws_b.path().join("tenant.txt")).unwrap(),
        "owned-by-tenant-beta"
    );

    remote_exec::unregister_session_worker(&scoped_a).await;
    remote_exec::unregister_session_worker(&scoped_b).await;
    wa.abort();
    wb.abort();
}

#[tokio::test]
async fn serverless_gateway_never_exposes_selfdev_tools() {
    let provider: Arc<dyn Provider> = Arc::new(WriteToolProvider::default());
    let registry = serverless_registry(provider).await;
    let names = registry.tool_names().await;
    for blocked in SERVERLESS_BLOCKED_TOOLS {
        assert!(
            !names.iter().any(|n| n == blocked),
            "{blocked} must never be registered in serverless runtime: {names:?}"
        );
    }
}

#[path = "serverless_runtime/rolling_handoff_tests.rs"]
mod rolling_handoff;

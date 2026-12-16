//! Purpose: Exercise client metadata, operator authorization, rate limits and recovery over HTTP.
//! Invariants: Fixtures use temporary storage and local sockets. Assertions cover rejected requests and successful reload recovery.
//! Outbound module/file tree:
//! crates/jcode-serverless/src/gateway/tests.rs
//! ├── crates/jcode-build-meta/src/lib.rs
//! ├── crates/jcode-serverless/src/auth_proxy.rs
//! ├── crates/jcode-serverless/src/gateway.rs
//! ├── crates/jcode-serverless/src/gateway/admin.rs
//! ├── crates/jcode-serverless/src/gateway/client_identity.rs
//! ├── crates/jcode-serverless/src/gateway/exchange.rs
//! ├── crates/jcode-serverless/src/gateway/metrics.rs
//! ├── crates/jcode-serverless/src/gateway/oplog.rs
//! ├── crates/jcode-serverless/src/gateway/startup.rs
//! ├── crates/jcode-serverless/src/gateway/tests/tenants.rs
//! ├── crates/jcode-serverless/src/lib.rs
//! ├── external: serde_json [test]
//! ├── external: std [test]
//! ├── external: tempfile [test]
//! └── external: tokio [test]
//! Inbound consuming file tree:
//! crates/jcode-serverless/src/gateway/tests.rs
//! ├── crates/jcode-serverless/src/gateway.rs
//! └── crates/jcode-serverless/src/gateway/tests/tenants.rs
use super::*;

mod tenants;

#[test]
fn legacy_turn_context_never_grants_automatic_account_rotation() {
    let context: TurnContext = serde_json::from_value(serde_json::json!({
        "route":{"model":"gpt-future","api_method":"openai-oauth@work"}
    }))
    .unwrap();
    assert!(!context.allow_account_failover);
    assert_eq!(context.reasoning_effort, None);
}

#[test]
fn oauth_metadata_roundtrips_through_gateway_without_persistence() {
    let metadata = serde_json::json!({"anthropic#2": {
        "provider":"anthropic", "refresh_token":"private-refresh",
        "expires_at_unix_ms":123456, "account_id":null, "id_token":null
    }});
    let request = serde_json::json!({
        "account_token":"account", "credentials":{"anthropic#2":"access"},
        "routing":{"version":1,"failover_enabled":true,"routes":[]},
        "oauth_credentials":metadata,
    });
    let request: AuthExchangeRequest = serde_json::from_value(request).unwrap();
    let forwarded: serde_json::Value =
        serde_json::from_str(&request.vault_import_payload().unwrap()).unwrap();
    assert_eq!(forwarded["oauth_credentials"], metadata);
    assert_eq!(forwarded["credentials"]["anthropic#2"], "access");
    let mut unbound = request.clone();
    unbound.routing = None;
    assert!(unbound.vault_import_payload().is_err());
    let legacy: AuthExchangeRequest = serde_json::from_value(
        serde_json::json!({"account_token":"account", "credentials":{"openai":"api-key"}}),
    )
    .unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&legacy.vault_import_payload().unwrap()).unwrap(),
        serde_json::json!({"openai":"api-key"})
    );
}

#[test]
fn client_version_is_a_bounded_ascii_token() {
    let limit = "a".repeat(64);
    assert_eq!(client_version(&limit), Some(limit.as_str()));
    for invalid in ["", "1 2", "1\t2", "1/2", "版", &"a".repeat(65)] {
        assert_eq!(client_version(invalid), None);
    }
}

#[test]
fn os_allowlist_rejects_unrecognized_or_oversized_values() {
    for invalid in ["", "linux/amd64", "linux\x1b", "Línux", &"a".repeat(128)] {
        assert_eq!(client_os(invalid), None);
    }
}

async fn http_call(
    addr: SocketAddr,
    method: &str,
    path: &str,
    grant: Option<&str>,
    body: &str,
) -> String {
    http_call_with_client_headers(addr, method, path, grant, body, None, None).await
}

async fn http_call_with_client_headers(
    addr: SocketAddr,
    method: &str,
    path: &str,
    grant: Option<&str>,
    body: &str,
    version: Option<&str>,
    os: Option<&str>,
) -> String {
    let mut sock = TcpStream::connect(addr).await.unwrap();
    let mut req = format!("{method} {path} HTTP/1.1\r\nHost: localhost\r\n");
    if let Some(os) = os {
        req.push_str(&format!("X-Jcode-Client-OS: {os}\r\n"));
    }
    if let Some(v) = version {
        req.push_str(&format!("X-Jcode-Client-Version: {v}\r\n"));
    }
    if let Some(g) = grant {
        req.push_str(&format!("{GRANT_HEADER}: {g}\r\n"));
    }
    req.push_str(&format!(
        "Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    ));
    sock.write_all(req.as_bytes()).await.unwrap();
    sock.flush().await.unwrap();
    let mut resp = String::new();
    sock.read_to_string(&mut resp).await.unwrap();
    resp
}

#[tokio::test]
async fn gateway_enforces_admin_token_body_limit_and_rate_limit() {
    let dir = tempfile::tempdir().unwrap();
    let signer = TenantGrantSigner::new(SecretString::new("sec-test-key"));
    let exec: TurnExecutor = Arc::new(|_ctx, _sid, _req| {
        Box::pin(async {
            Ok(TurnResult {
                usage: Some(TurnUsage {
                    execution_env: Some("private-station".into()),
                    execution_env_local: Some(false),
                    model: "measured-model".into(),
                    tokens: Some(25),
                    input_tokens: Some(23),
                    output_tokens: Some(2),
                    api_cost_usd: Some(0.125),
                }),
                served_account: None,
                context: None,
                response: "ok".to_string(),
            })
        })
    });
    let gw = ServerlessGateway::start_with_handlers(
        "127.0.0.1:0".parse().unwrap(),
        dir.path().to_path_buf(),
        "http://127.0.0.1:8787".to_string(),
        signer.clone(),
        GatewayHandlers {
            turn_executor: Some(exec),
            worker_attach: None,
            account_verifier: None,
            reload_handler: None,
            admin_token: Some(SecretString::new("super-secret-admin")),
            max_turns_per_minute: Some(2),
        },
    )
    .await
    .unwrap();

    // 1. /v1/admin/status rejects missing or wrong token, accepts valid token.
    let no_tok = http_call(gw.addr(), "GET", "/v1/admin/status", None, "").await;
    assert!(no_tok.contains("401 Unauthorized"), "{no_tok}");

    let mut sock = TcpStream::connect(gw.addr()).await.unwrap();
    let bad_req = format!(
        "GET /v1/admin/status HTTP/1.1\r\nHost: localhost\r\n{ADMIN_TOKEN_HEADER}: wrong\r\nConnection: close\r\n\r\n"
    );
    sock.write_all(bad_req.as_bytes()).await.unwrap();
    let mut bad_resp = String::new();
    sock.read_to_string(&mut bad_resp).await.unwrap();
    assert!(bad_resp.contains("403 Forbidden"), "{bad_resp}");

    let mut sock = TcpStream::connect(gw.addr()).await.unwrap();
    let ok_req = format!(
        "GET /v1/admin/status HTTP/1.1\r\nHost: localhost\r\n{ADMIN_TOKEN_HEADER}: super-secret-admin\r\nConnection: close\r\n\r\n"
    );
    sock.write_all(ok_req.as_bytes()).await.unwrap();
    let mut ok_resp = String::new();
    sock.read_to_string(&mut ok_resp).await.unwrap();
    assert!(
        ok_resp.contains("200 OK") && ok_resp.contains(r#""ok":true"#),
        "{ok_resp}"
    );

    // 2. Oversized Content-Length rejected with 413 before allocation.
    let mut sock = TcpStream::connect(gw.addr()).await.unwrap();
    let big_req = format!(
        "POST /v1/sessions/s1/turn HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        MAX_BODY_BYTES + 1
    );
    sock.write_all(big_req.as_bytes()).await.unwrap();
    let mut big_resp = String::new();
    sock.read_to_string(&mut big_resp).await.unwrap();
    assert!(big_resp.contains("413 Payload Too Large"), "{big_resp}");

    // 3. Per-tenant rate limit (2/min) blocks 3rd turn with 429.
    let grant = signer.issue(&TenantId::remote("rate-tenant").unwrap(), "anthropic", 60);
    let r1 = http_call(
        gw.addr(),
        "POST",
        "/v1/sessions/s1/turn",
        Some(grant.expose()),
        r#"{"prompt":"1"}"#,
    )
    .await;
    let r2 = http_call_with_client_headers(
        gw.addr(),
        "POST",
        "/v1/sessions/s1/turn",
        Some(grant.expose()),
        r#"{"prompt":"2","plan_title":"A plan","runtime_version":"impersonated"}"#,
        Some("v1.2.3-dev+abc"),
        Some("WiNdOwS"),
    )
    .await;
    let r3 = http_call(
        gw.addr(),
        "POST",
        "/v1/sessions/s1/turn",
        Some(grant.expose()),
        r#"{"prompt":"3"}"#,
    )
    .await;
    assert!(r1.contains("200 OK"), "{r1}");
    assert!(!r1.contains("private-station"));
    assert!(!r1.contains("execution_env_local"));
    assert!(r2.contains("200 OK"), "{r2}");
    assert!(r3.contains("429 Too Many Requests"), "{r3}");

    let mut sock = TcpStream::connect(gw.addr()).await.unwrap();
    sock.write_all(ok_req.as_bytes()).await.unwrap();
    let mut response = String::new();
    sock.read_to_string(&mut response).await.unwrap();
    let (_, body) = response.split_once("\r\n\r\n").unwrap();
    let status: GatewayStatusSnapshot = serde_json::from_str(body).unwrap();
    assert_eq!(status.version, metrics::deployment_revision());
    assert_eq!(
        status.runtime_semver.as_deref(),
        Some(jcode_build_meta::semver())
    );
    let last_error = status.session_usage[0].last_error.clone().unwrap();
    assert_eq!(last_error.message, "429: tenant rate limit exceeded");
    assert!(last_error.at_unix_s > 0);
    assert_eq!(
        status.session_usage,
        vec![SessionUsageSnapshot {
            prompt_count: Some(2),
            last_error: Some(last_error),
            execution_env: Some("private-station".into()),
            execution_env_local: Some(false),
            last_prompt: Some("2".into()),
            stable_version_at_use: None,
            runtime_version: Some(jcode_build_meta::semver().to_owned()),
            plan_title: Some("A plan".into()),
            client_os: Some("windows".into()),
            client_version: Some("v1.2.3-dev+abc".into()),
            tenant_id: "rate-tenant".into(),
            session_id: "s1".into(),
            provider: Some("anthropic".into()),
            model: Some("measured-model".into()),
            tokens: Some(50),
            input_tokens: Some(46),
            output_tokens: Some(4),
            api_cost_usd: Some(0.25),
        }]
    );
}

#[tokio::test]
async fn gateway_recovers_inflight_checkpoints_on_boot_and_handles_event_driven_reload() {
    let dir = tempfile::tempdir().unwrap();
    let signer = TenantGrantSigner::new(SecretString::new("reload-test-key"));
    let tenant = TenantId::remote("alice-resume").unwrap();

    // 1. Seed an interrupted in-flight checkpoint left by a previous binary before reload.
    let grant = signer.issue(&tenant, "anthropic", 60);
    let ctx = TenantContext::remote(
        tenant.clone(),
        dir.path(),
        "http://127.0.0.1:8787".to_string(),
        grant.clone(),
    )
    .unwrap();
    let cp = TurnCheckpoint {
        context: None,
        tenant_id: tenant.as_key().to_string(),
        session_id: "s-interrupted".to_string(),
        prompt: "finish refactor".to_string(),
        provider: "anthropic".to_string(),
        in_flight: true,
        updated_at_unix_s: now_unix_s(),
    };
    ctx.store
        .write_scoped(
            "sessions/s-interrupted.checkpoint.json",
            &serde_json::to_vec(&cp).unwrap(),
        )
        .unwrap();

    // 2. Boot the new gateway generation; it should detect & resume the checkpoint automatically.
    let exec: TurnExecutor = Arc::new(|_ctx, sid, req| {
        Box::pin(async move {
            Ok(TurnResult {
                usage: None,
                served_account: None,
                context: None,
                response: format!("resumed:{sid}:{}", req.prompt),
            })
        })
    });
    let reload: ReloadHandler = Arc::new(|req| {
        Box::pin(async move {
            Ok(format!(
                "triggered reload for {}",
                req.release_tag.unwrap_or_else(|| "latest".to_string())
            ))
        })
    });
    let gw = ServerlessGateway::start_with_handlers(
        "127.0.0.1:0".parse().unwrap(),
        dir.path().to_path_buf(),
        "http://127.0.0.1:8787".to_string(),
        signer,
        GatewayHandlers {
            turn_executor: Some(exec),
            reload_handler: Some(reload),
            admin_token: Some(SecretString::new("release-hook-secret")),
            ..Default::default()
        },
    )
    .await
    .unwrap();

    // Wait briefly for the background boot-resume task to finish.
    for _ in 0..40 {
        if let Ok(raw) = ctx.store.read_scoped("sessions/s-interrupted.json")
            && String::from_utf8_lossy(&raw).contains("resumed:s-interrupted:finish refactor")
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    let saved = String::from_utf8(
        ctx.store
            .read_scoped("sessions/s-interrupted.json")
            .unwrap(),
    )
    .unwrap();
    assert!(
        saved.contains("resumed:s-interrupted:finish refactor"),
        "{saved}"
    );

    // Checkpoint should now be cleared (in_flight == false).
    let cleared: TurnCheckpoint = serde_json::from_slice(
        &ctx.store
            .read_scoped("sessions/s-interrupted.checkpoint.json")
            .unwrap(),
    )
    .unwrap();
    assert!(!cleared.in_flight);

    // 3. Event-driven POST /v1/admin/reload rejects unauth (401) and accepts valid admin token (202).
    let unauth = http_call(
        gw.addr(),
        "POST",
        "/v1/admin/reload",
        None,
        r#"{"release_tag":"v1.2.0"}"#,
    )
    .await;
    assert!(unauth.contains("401 Unauthorized"), "{unauth}");

    let mut sock = TcpStream::connect(gw.addr()).await.unwrap();
    let body = r#"{"release_tag":"v1.2.0"}"#;
    let req = format!(
        "POST /v1/admin/reload HTTP/1.1\r\nHost: localhost\r\n{ADMIN_TOKEN_HEADER}: release-hook-secret\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    sock.write_all(req.as_bytes()).await.unwrap();
    let mut resp = String::new();
    sock.read_to_string(&mut resp).await.unwrap();
    assert!(
        resp.contains("202 Accepted") && resp.contains("triggered reload for v1.2.0"),
        "{resp}"
    );
}

#[test]
fn admin_session_path_rejects_traversal() {
    let root = std::path::Path::new("/srv");
    assert_eq!(
        super::admin_session_path(root, "t-1/session_a_1").unwrap(),
        root.join("tenants/t-1/sessions/session_a_1.json")
    );
    for bad in [
        "t/../x",
        "../t/s",
        "t/s/extra",
        "t/",
        "/s",
        "t/s.json",
        "t%2F/s",
    ] {
        assert!(super::admin_session_path(root, bad).is_none(), "{bad}");
    }
}

#[tokio::test]
async fn admin_logs_require_token_and_return_recent_lines() {
    let dir = tempfile::tempdir().unwrap();
    let gw = ServerlessGateway::start_with_handlers(
        "127.0.0.1:0".parse().unwrap(),
        dir.path().to_path_buf(),
        "http://127.0.0.1:8787".to_string(),
        TenantGrantSigner::new(SecretString::new("logs-key")),
        GatewayHandlers {
            admin_token: Some(SecretString::new("logs-admin")),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    oplog::log("admin-logs-test marker sk-secret");
    let denied = http_call(gw.addr(), "GET", "/v1/admin/logs", None, "").await;
    assert!(denied.contains("403"), "{denied}");
    let mut sock = TcpStream::connect(gw.addr()).await.unwrap();
    let req = format!(
        "GET /v1/admin/logs?limit=2000 HTTP/1.1\r\nHost: localhost\r\n{ADMIN_TOKEN_HEADER}: logs-admin\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    );
    sock.write_all(req.as_bytes()).await.unwrap();
    let mut resp = String::new();
    sock.read_to_string(&mut resp).await.unwrap();
    assert!(
        resp.contains("200 OK") && resp.contains("admin-logs-test marker <redacted>"),
        "{resp}"
    );
    assert!(!resp.contains("sk-secret"));
}

#[test]
fn admin_transcript_view_falls_back_to_in_flight_checkpoint() {
    let cp = br#"{"tenant_id":"t","session_id":"s","prompt":"hello","provider":"p","in_flight":true,"updated_at_unix_s":1}"#;
    let body = super::admin_transcript_view(None, Some(cp.to_vec()), Some(Default::default()))
        .expect("view");
    let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(v["relay_history"][0]["content"][0]["text"], "hello");
    assert!(v["live_progress"].is_object());
    assert_eq!(v["turn_started_at"], 1);
    let abandoned = super::admin_transcript_view(None, Some(cp.to_vec()), None).unwrap();
    let abandoned: serde_json::Value = serde_json::from_slice(&abandoned).unwrap();
    assert_eq!(
        abandoned.get("live_progress"),
        Some(&serde_json::Value::Null)
    );
    assert!(super::admin_transcript_view(None, None, None).is_none());
    let saved = br#"{"turns":[]}"#.to_vec();
    let done = br#"{"tenant_id":"t","session_id":"s","prompt":"x","provider":"p","in_flight":false,"updated_at_unix_s":1}"#;
    assert_eq!(
        super::admin_transcript_view(Some(saved.clone()), Some(done.to_vec()), None),
        Some(saved)
    );
}

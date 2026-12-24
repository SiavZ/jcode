//! Purpose: Exercise client metadata, chat key guards and restart recovery over HTTP.
//! Invariants: Fixtures use temporary storage and local sockets. Assertions cover rejected requests and successful reload recovery.
//! Outbound module/file tree:
//! crates/jcode-serverless/src/gateway/tests.rs
//! ├── crates/jcode-serverless/src/auth_proxy.rs
//! ├── crates/jcode-serverless/src/gateway.rs
//! ├── crates/jcode-serverless/src/gateway/client_identity.rs
//! ├── crates/jcode-serverless/src/gateway/exchange.rs
//! ├── crates/jcode-serverless/src/gateway/metrics.rs
//! ├── crates/jcode-serverless/src/gateway/oplog.rs
//! ├── crates/jcode-serverless/src/gateway/startup.rs
//! ├── crates/jcode-serverless/src/gateway/tests/admin.rs
//! ├── crates/jcode-serverless/src/gateway/tests/tenants.rs
//! ├── crates/jcode-serverless/src/lib.rs
//! ├── external: serde_json [test]
//! ├── external: std [test]
//! ├── external: tempfile [test]
//! └── external: tokio [test]
//! Inbound consuming file tree:
//! crates/jcode-serverless/src/gateway/tests.rs
//! ├── crates/jcode-serverless/src/gateway.rs
//! ├── crates/jcode-serverless/src/gateway/tests/admin.rs
//! └── crates/jcode-serverless/src/gateway/tests/tenants.rs
use super::*;

mod admin;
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
async fn chat_keys_never_reach_checkpoints_or_turn_dispatch() {
    use serde_json::json;

    let root = tempfile::tempdir().unwrap();
    let signer = TenantGrantSigner::new(SecretString::new("guard-test-signer"));
    let grant = signer.issue(&TenantId::remote("guard").unwrap(), "openai", 60);
    let gateway = ServerlessGateway::start(
        "127.0.0.1:0".parse().unwrap(),
        root.path().to_owned(),
        "http://127.0.0.1:0".into(),
        signer,
    )
    .await
    .unwrap();
    let key = "hf_0123456789abcdefghijklmnopqrstuvwxyz";
    let turn = "/v1/sessions/start/turn";
    for (path, body) in [
        (turn, json!({"provider":"openai", "prompt":key})),
        (
            turn,
            json!({"provider":"openai", "prompt":"", "context":{
                "current_message":{"role":"user", "content":[{"type":"text", "text":key}]}
            }}),
        ),
        (
            "/v1/sessions/start/turns/first/interleave",
            json!({"content":key}),
        ),
    ] {
        let reply = http_call(
            gateway.addr(),
            "POST",
            path,
            Some(grant.expose()),
            &body.to_string(),
        )
        .await;
        assert!(
            reply.contains("400 Bad Request") && reply.contains("/login key"),
            "{reply}"
        );
        assert!(!reply.contains(key));
    }
    let store = root.path().join("tenants/guard");
    assert!(!store.join("sessions/start.checkpoint.json").exists());
    assert!(!store.join("onboarding.json").exists());
    assert!(super::turn_log::read(root.path(), "guard", "start").is_empty());
    let status = http_call(gateway.addr(), "GET", "/v1/admin/status", None, "").await;
    assert!(status.contains(r#""total_turns":0"#));
}

#[test]
fn chat_keys_in_legacy_failed_history_do_not_block_the_next_message() {
    use serde_json::json;
    let key = "hf_0123456789abcdefghijklmnopqrstuvwxyz";
    let mut request: TurnRequest = serde_json::from_value(json!({
        "prompt": "hello", "context": {"history":[
            {"role":"user", "content":[{"type":"text", "text":key}]},
            {"role":"assistant", "content":[{"type":"text", "text":"code sample"}]},
            {"role":"user", "content":[{"type":"tool_result", "text":key}]}
        ]}
    }))
    .unwrap();
    request.guard_chat_keys().unwrap();
    let history = &request.context.as_ref().unwrap().history;
    assert_eq!(history[0]["content"][0]["text"], "[redacted key]");
    assert_eq!(history[1]["content"][0]["text"], "code sample");
    assert_eq!(history[2]["content"][0]["text"], key);
    assert_eq!(request.prompt, "hello");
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
        pending_turn_id: Some("original-turn".into()),
        pending_dispatch: Some(uuid::Uuid::new_v4().to_string()),
        updated_at_unix_s: now_unix_s(),
    };
    ctx.store()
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
        if let Ok(raw) = ctx.store().read_scoped("sessions/s-interrupted.json")
            && String::from_utf8_lossy(&raw).contains("resumed:s-interrupted:finish refactor")
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    let saved = String::from_utf8(
        ctx.store()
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
        &ctx.store()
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

//! Purpose: Exercise tenant isolation, concurrent live turns and account exchange through a local auth proxy.
//! Invariants: Distinct grants cannot read each other’s sessions. Mock upstream requests must use the matching tenant account.
//! Outbound module/file tree:
//! crates/jcode-serverless/src/gateway/tests/tenants.rs
//! ├── crates/jcode-serverless/src/auth_proxy.rs
//! ├── crates/jcode-serverless/src/gateway.rs
//! ├── crates/jcode-serverless/src/gateway/startup.rs
//! ├── crates/jcode-serverless/src/gateway/tests.rs
//! ├── crates/jcode-serverless/src/lib.rs
//! ├── external: anyhow [test]
//! ├── external: serde_json [test]
//! ├── external: std [test]
//! ├── external: tempfile [test]
//! └── external: tokio [test]
use super::*;

#[tokio::test]
async fn gateway_isolates_tenant_sessions_and_rejects_unauthenticated() {
    let dir = tempfile::tempdir().unwrap();
    let signer = TenantGrantSigner::new(SecretString::new("gateway-test-key"));
    let gw = ServerlessGateway::start(
        "127.0.0.1:0".parse().unwrap(),
        dir.path().to_path_buf(),
        "http://127.0.0.1:8787".to_string(),
        signer.clone(),
    )
    .await
    .unwrap();

    let health = http_call(gw.addr(), "GET", "/health", None, "").await;
    assert!(
        health.contains("200 OK") && health.contains(r#""ok":true"#),
        "{health}"
    );
    assert!(
        health.contains(CAP_EXEC_WORKER_V1) && health.contains(CAP_TURNS_V1),
        "{health}"
    );

    // Self-dev / custom client missing a required capability gets 426 with exact missing list.
    let grant_cap = signer.issue(&TenantId::remote("tenant-cap").unwrap(), "anthropic", 60);
    let mut sock = TcpStream::connect(gw.addr()).await.unwrap();
    let req = format!(
        "POST /v1/sessions/s1/turn HTTP/1.1\r\nHost: localhost\r\n{GRANT_HEADER}: {}\r\n{CAPABILITIES_HEADER}: probe_env.v1\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}",
        grant_cap.expose()
    );
    sock.write_all(req.as_bytes()).await.unwrap();
    sock.flush().await.unwrap();
    let mut cap_resp = String::new();
    sock.read_to_string(&mut cap_resp).await.unwrap();
    assert!(
        cap_resp.contains("426 Upgrade Required") && cap_resp.contains(CAP_TURNS_V1),
        "{cap_resp}"
    );

    let unauth = http_call(gw.addr(), "GET", "/v1/sessions/s1", None, "").await;
    assert!(unauth.contains("401 Unauthorized"), "{unauth}");

    let grant_a = signer.issue(&TenantId::remote("tenant-a").unwrap(), "gateway", 60);
    let grant_b = signer.issue(&TenantId::remote("tenant-b").unwrap(), "gateway", 60);

    let invite = "/v1/feedback/invite/s1";
    assert!(
        http_call(gw.addr(), "POST", invite, None, "")
            .await
            .contains("401 Unauthorized")
    );
    assert!(
        http_call(gw.addr(), "POST", invite, Some(grant_a.expose()), "")
            .await
            .ends_with("false")
    );

    // A transcript upload must not be able to forge a gateway checkpoint.
    for id in ["s1.checkpoint", "s1%2echeckpoint"] {
        let forged = http_call(
            gw.addr(),
            "PUT",
            &format!("/v1/sessions/{id}"),
            Some(grant_a.expose()),
            "{}",
        )
        .await;
        assert!(forged.contains("400 Bad Request"));
    }
    assert!(
        !dir.path()
            .join("tenants/tenant-a/sessions/s1.checkpoint.json")
            .exists()
    );

    let put_a = http_call(
        gw.addr(),
        "PUT",
        "/v1/sessions/s1",
        Some(grant_a.expose()),
        r#"{"secret":"A"}"#,
    )
    .await;
    assert!(put_a.contains("200 OK"), "{put_a}");

    // Tenant A sees its own session; Tenant B gets 404 for the same session ID.
    let get_a = http_call(
        gw.addr(),
        "GET",
        "/v1/sessions/s1",
        Some(grant_a.expose()),
        "",
    )
    .await;
    assert!(
        get_a.contains("200 OK") && get_a.contains(r#"{"secret":"A"}"#),
        "{get_a}"
    );

    let get_b = http_call(
        gw.addr(),
        "GET",
        "/v1/sessions/s1",
        Some(grant_b.expose()),
        "",
    )
    .await;
    assert!(
        get_b.contains("404 Not Found") && !get_b.contains(r#"{"secret":"A"}"#),
        "{get_b}"
    );
}

#[tokio::test]
async fn gateway_executes_live_turns_through_auth_proxy_with_zero_cross_tenant_leakage() {
    use crate::auth_proxy::{AuthProxyServer, TenantSecretVault};

    // 1. Mock upstream LLM server returning the Authorization header + prompt it saw.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream_addr = listener.local_addr().unwrap();
    let _upstream = tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut reader = BufReader::new(&mut sock);
                let mut auth = String::new();
                let mut cl = 0usize;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).await.unwrap_or(0) == 0
                        || line == "\r\n"
                        || line == "\n"
                    {
                        break;
                    }
                    if let Some((k, v)) = line.split_once(':') {
                        if k.trim().eq_ignore_ascii_case("authorization") {
                            auth = v.trim().to_string();
                        } else if k.trim().eq_ignore_ascii_case("content-length") {
                            cl = v.trim().parse().unwrap_or(0);
                        }
                    }
                }
                let mut body = vec![0u8; cl];
                if cl > 0 {
                    let _ = reader.read_exact(&mut body).await;
                }
                drop(reader);
                let reply = format!(
                    "upstream_auth={auth}|body={}",
                    String::from_utf8_lossy(&body)
                );
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
                    reply.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
                let _ = sock.flush().await;
            });
        }
    });

    // 2. AuthProxy holds tenant secrets; ServerlessGateway holds ZERO secrets.
    let signer = TenantGrantSigner::new(SecretString::new("e2e-signing-key"));
    let vault = TenantSecretVault::new();
    let tenant_a = TenantId::remote("tenant-a").unwrap();
    let tenant_b = TenantId::remote("tenant-b").unwrap();
    vault.insert(&tenant_a, "anthropic", SecretString::new("LIVE_KEY_A"));
    vault.insert(&tenant_b, "anthropic", SecretString::new("LIVE_KEY_B"));

    let proxy = AuthProxyServer::start(
        "127.0.0.1:0".parse().unwrap(),
        upstream_addr,
        signer.clone(),
        vault,
    )
    .await
    .unwrap();

    let dir = tempfile::tempdir().unwrap();
    let gw = ServerlessGateway::start(
        "127.0.0.1:0".parse().unwrap(),
        dir.path().to_path_buf(),
        format!("http://{}", proxy.addr()),
        signer.clone(),
    )
    .await
    .unwrap();

    let grant_a = signer.issue(&tenant_a, "anthropic", 60);
    let grant_b = signer.issue(&tenant_b, "anthropic", 60);

    // 3. Fire concurrent live turns for Tenant A and Tenant B on the same session ID.
    let (turn_a, turn_b) = tokio::join!(
        http_call(
            gw.addr(),
            "POST",
            "/v1/sessions/s1/turn",
            Some(grant_a.expose()),
            r#"{"prompt":"hello from A","provider":"anthropic"}"#,
        ),
        http_call(
            gw.addr(),
            "POST",
            "/v1/sessions/s1/turn",
            Some(grant_b.expose()),
            r#"{"prompt":"hello from B","provider":"anthropic"}"#,
        ),
    );

    assert!(
        turn_a.contains("200 OK") && turn_a.contains("Bearer LIVE_KEY_A"),
        "{turn_a}"
    );
    assert!(
        !turn_a.contains("LIVE_KEY_B") && !turn_a.contains("hello from B"),
        "{turn_a}"
    );

    assert!(
        turn_b.contains("200 OK") && turn_b.contains("Bearer LIVE_KEY_B"),
        "{turn_b}"
    );
    assert!(
        !turn_b.contains("LIVE_KEY_A") && !turn_b.contains("hello from A"),
        "{turn_b}"
    );

    // 4. Verify persisted transcripts in TenantStore are strictly isolated.
    let public = http_call(gw.addr(), "GET", "/v1/admin/status", None, "").await;
    assert!(public.contains("200 OK") && public.contains("session_usage"));
    assert!(!public.contains("last_prompt") && !public.contains("hello from"));
    let saved_a = http_call(
        gw.addr(),
        "GET",
        "/v1/sessions/s1",
        Some(grant_a.expose()),
        "",
    )
    .await;
    assert!(
        saved_a.contains("hello from A") && !saved_a.contains("hello from B"),
        "{saved_a}"
    );

    let saved_b = http_call(
        gw.addr(),
        "GET",
        "/v1/sessions/s1",
        Some(grant_b.expose()),
        "",
    )
    .await;
    assert!(
        saved_b.contains("hello from B") && !saved_b.contains("hello from A"),
        "{saved_b}"
    );
}

#[tokio::test]
async fn jcode_account_exchange_imports_byok_credentials_into_auth_proxy_and_runs_turn() {
    use crate::auth_proxy::{AuthProxyServer, TenantSecretVault};

    // 1. Mock upstream LLM server echoing the Authorization header it received.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream_addr = listener.local_addr().unwrap();
    let _upstream = tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut reader = BufReader::new(&mut sock);
                let mut auth = String::new();
                let mut cl = 0usize;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).await.unwrap_or(0) == 0
                        || line == "\r\n"
                        || line == "\n"
                    {
                        break;
                    }
                    if let Some((k, v)) = line.split_once(':') {
                        if k.trim().eq_ignore_ascii_case("authorization") {
                            auth = v.trim().to_string();
                        } else if k.trim().eq_ignore_ascii_case("content-length") {
                            cl = v.trim().parse().unwrap_or(0);
                        }
                    }
                }
                let mut body = vec![0u8; cl];
                if cl > 0 {
                    let _ = reader.read_exact(&mut body).await;
                }
                drop(reader);
                let reply = format!("byok_auth={auth}");
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
                    reply.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
                let _ = sock.flush().await;
            });
        }
    });

    let signer = TenantGrantSigner::new(SecretString::new("byok-exchange-key"));
    let vault = TenantSecretVault::new();
    let proxy = AuthProxyServer::start(
        "127.0.0.1:0".parse().unwrap(),
        upstream_addr,
        signer.clone(),
        vault,
    )
    .await
    .unwrap();

    let verifier: AccountVerifier = Arc::new(|tok| {
        Box::pin(async move {
            if tok == "jcode-acct-alice" {
                TenantId::remote("user-alice")
            } else if tok == "local-fixture" {
                Ok(TenantId::Local)
            } else {
                anyhow::bail!("unknown account token")
            }
        })
    });

    let dir = tempfile::tempdir().unwrap();
    let gw = ServerlessGateway::start_with_handlers(
        "127.0.0.1:0".parse().unwrap(),
        dir.path().to_path_buf(),
        format!("http://{}", proxy.addr()),
        signer,
        GatewayHandlers {
            account_verifier: Some(verifier),
            ..Default::default()
        },
    )
    .await
    .unwrap();

    // Invalid Jcode account token rejected with 401.
    let bad = http_call(
        gw.addr(),
        "POST",
        "/v1/auth/exchange",
        None,
        r#"{"account_token":"bogus","provider":"anthropic"}"#,
    )
    .await;
    assert!(bad.contains("401 Unauthorized"), "{bad}");

    let local = http_call(gw.addr(), "POST", "/v1/auth/exchange", None,
        r#"{"account_token":"local-fixture","provider":"anthropic","account_email":"test@example.org"}"#).await;
    assert!(local.starts_with("HTTP/1.1 401"));
    assert!(!dir.path().join("account.json").exists());
    assert!(!dir.path().join("tenants/local").exists());

    // Valid Jcode account token exchanges for a grant AND imports Alice's BYOK key into AuthProxy.
    let exch = http_call(
        gw.addr(),
        "POST",
        "/v1/auth/exchange",
        None,
        r#"{"account_token":"jcode-acct-alice","provider":"anthropic","credentials":{"anthropic":"ALICE_BYOK_KEY"}}"#,
    )
    .await;
    assert!(exch.contains("200 OK"), "{exch}");
    let (_, json_body) = exch.split_once("\r\n\r\n").unwrap();
    let parsed: serde_json::Value = serde_json::from_str(json_body).unwrap();
    let grant = parsed["grant"].as_str().unwrap();
    assert_eq!(parsed["imported_providers"], 1);

    // The optional manifest must survive the authenticated gateway-to-proxy
    // exchange, not merely deserialize successfully at either end.
    let policy_exchange = http_call(
        gw.addr(),
        "POST",
        "/v1/auth/exchange",
        None,
        &serde_json::json!({
            "account_token":"jcode-acct-alice","provider":"anthropic",
            "credentials":{"anthropic":"ALICE_BYOK_KEY"},
            "routing":{"version":1,"failover_enabled":false,"routes":[{
                "slot":"anthropic","account_key":"anthropic-api","provider":"anthropic",
                "priority":2,"auto_switch":false
            }]}
        })
        .to_string(),
    )
    .await;
    assert!(policy_exchange.contains("200 OK"), "{policy_exchange}");
    let policy = http_call(proxy.addr(), "GET", "/v1/vault/routing", Some(grant), "").await;
    assert!(policy.contains("200 OK"), "{policy}");
    assert!(!policy.contains("ALICE_BYOK_KEY"));
    let policy: serde_json::Value =
        serde_json::from_str(policy.split_once("\r\n\r\n").unwrap().1).unwrap();
    assert_eq!(
        policy["routing"]["routes"][0]["account_key"],
        "anthropic-api"
    );
    assert_eq!(policy["routing"]["routes"][0]["auto_switch"], false);
    assert_eq!(policy["routing"]["failover_enabled"], false);

    let empty = http_call(
        gw.addr(), "POST", "/v1/auth/exchange", None,
        r#"{"account_token":"jcode-acct-alice","provider":"anthropic","credentials":{},"routing":{"version":1,"failover_enabled":true,"routes":[]}}"#,
    ).await;
    assert!(empty.starts_with("HTTP/1.1 400 Bad Request"));
    let renewal = http_call(
        gw.addr(),
        "POST",
        "/v1/auth/exchange",
        None,
        r#"{"account_token":"jcode-acct-alice","provider":"anthropic","credentials":{}}"#,
    )
    .await;
    assert!(renewal.starts_with("HTTP/1.1 200 OK"));
    let unchanged = http_call(proxy.addr(), "GET", "/v1/vault/routing", Some(grant), "").await;
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(unchanged.split_once("\r\n\r\n").unwrap().1)
            .unwrap(),
        policy
    );

    // Legacy clients defaulted to Anthropic even with only Gemini slots.
    // Reject during bootstrap without replacing Alice's working vault.
    let unsupported = http_call(
        gw.addr(),
        "POST",
        "/v1/auth/exchange",
        None,
        r#"{"account_token":"jcode-acct-alice","provider":"anthropic","credentials":{"gemini":"secret-a","gemini#2":"secret-b"}}"#,
    )
    .await;
    assert!(unsupported.contains("400 Bad Request"), "{unsupported}");
    assert!(unsupported.contains("--no-serverless"));
    assert!(!unsupported.contains("secret-"));

    // Alice immediately executes a turn using her imported BYOK credential!
    let turn = http_call(
        gw.addr(),
        "POST",
        "/v1/sessions/s-byok/turn",
        Some(grant),
        r#"{"prompt":"hi","provider":"anthropic"}"#,
    )
    .await;
    assert!(
        turn.contains("200 OK") && turn.contains("Bearer ALICE_BYOK_KEY"),
        "{turn}"
    );
}

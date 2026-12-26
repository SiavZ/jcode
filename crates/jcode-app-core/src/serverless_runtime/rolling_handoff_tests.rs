// Purpose: Resume a hosted session after a worker writes a file during handoff.
// Invariants: Verify the first write occurs once and a resumed turn cannot overwrite it.
// Outbound module/file tree:
// crates/jcode-app-core/src/serverless_runtime/rolling_handoff_tests.rs
// ├── crates/jcode-app-core/src/serverless_reverse_worker_tests.rs
// ├── crates/jcode-app-core/src/serverless_runtime.rs
// ├── crates/jcode-app-core/src/tool/remote_exec.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-serverless/src/auth_proxy.rs
// ├── crates/jcode-serverless/src/gateway.rs
// ├── external: anyhow [test]
// ├── external: reqwest [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// ├── external: tokio [test]
// └── external: uuid [test]
use super::*;

#[tokio::test]
async fn rolling_handoff_continues_after_write_exactly_once() -> Result<()> {
    use jcode_serverless::auth_proxy::GRANT_HEADER;
    use jcode_serverless::gateway::{ADMIN_TOKEN_HEADER, TURN_ID_HEADER};
    use serde_json::{Value, json};
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new()?;
    let root = tempfile::tempdir()?;
    let workspace = tempfile::tempdir()?;
    let tenant = TenantId::remote("rolling-test")?;
    let signer = || TenantGrantSigner::new(SecretString::new("roll-test-key"));
    let grant = signer().issue(&tenant, "anthropic", 600);
    let other = signer().issue(&TenantId::remote("other-tenant")?, "anthropic", 600);
    let gate = Arc::new(tokio::sync::Barrier::new(2));
    let provider = Arc::new(WriteToolProvider {
        first_tool: Some(gate.clone()),
        ..Default::default()
    });
    let shared = provider.clone();
    let factory: ProviderFactory = Arc::new(move |_, _| Ok(shared.clone()));
    let start = || {
        start_agent_gateway(
            "127.0.0.1:0".parse().unwrap(),
            root.path().into(),
            "http://127.0.0.1:1".into(),
            signer(),
            factory.clone(),
        )
    };
    let original = jcode_env::var_os("JCODE_ADMIN_TOKEN");
    crate::env::set_var("JCODE_ADMIN_TOKEN", "roll-admin");
    let old = start().await?;
    let new = start().await?;
    if let Some(value) = original {
        crate::env::set_var("JCODE_ADMIN_TOKEN", value)
    } else {
        crate::env::remove_var("JCODE_ADMIN_TOKEN")
    }
    let client = reqwest::Client::builder().no_proxy().build()?;
    let drain = format!("http://{}/v1/admin/drain", old.addr());
    assert_eq!(client.post(&drain).send().await?.status(), 403);
    let env = uuid::Uuid::new_v4();
    let scoped = scoped_session_id(&tenant, "handoff");
    let attach = |addr: std::net::SocketAddr| {
        let path = workspace.path().to_owned();
        let secret = grant.expose().to_owned();
        tokio::spawn(async move {
            remote_exec::connect_worker_to_gateway_ready(
                &addr.to_string(),
                "handoff",
                &secret,
                Some(&path),
                env,
                None,
            )
            .await
        })
    };
    let ready = || async {
        tokio::time::timeout(std::time::Duration::from_secs(120), async {
            while !remote_exec::list_envs(&scoped).iter().any(|e| e.online) {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
    };
    let worker = attach(old.addr());
    ready().await?;
    let body = json!({"prompt":"create the marker once", "provider":"anthropic","context":{"submitting_client_env":env.to_string()}});
    let post = |addr: std::net::SocketAddr, path: &str, auth: &str, turn: &str| {
        client
            .post(format!("http://{addr}/v1/sessions/handoff/{path}"))
            .header(GRANT_HEADER, auth)
            .header(TURN_ID_HEADER, turn)
            .header("x-jcode-handoff", "v1")
            .json(&body)
    };
    let first = post(old.addr(), "turn", grant.expose(), "logical-turn").send();
    let switch = async {
        gate.wait().await;
        client
            .post(&drain)
            .header(ADMIN_TOKEN_HEADER, "roll-admin")
            .send()
            .await?
            .error_for_status()?;
        gate.wait().await;
        Ok::<_, reqwest::Error>(())
    };
    let (first, ()) = tokio::time::timeout(std::time::Duration::from_secs(120), async {
        tokio::try_join!(first, switch)
    })
    .await??;
    let first: Value = serde_json::from_str(&first.text().await?)?;
    let token = first["handoff"]
        .as_str()
        .unwrap_or_else(|| panic!("missing receipt: {first}"));
    assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
    let path = workspace.path().join("marker.txt");
    assert_eq!(std::fs::read_to_string(&path)?, "hello from reverse worker");
    std::fs::write(&path, "must not overwrite")?;
    worker.abort();
    remote_exec::unregister_session_worker(&scoped).await;
    let worker = attach(new.addr());
    ready().await?;
    let resume = |auth: &str, turn: &str| {
        post(new.addr(), "resume", auth, turn).header("x-jcode-resume", token)
    };
    assert_eq!(
        resume(other.expose(), "logical-turn")
            .send()
            .await?
            .status(),
        409
    );
    assert_eq!(
        resume(grant.expose(), "wrong-turn").send().await?.status(),
        409
    );
    // A worker can outlive the old coordinator. Keep the same resume request
    // pending while it owns the journal, without consuming a second receipt.
    let draining = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(root.path().join("tenants/rolling-test/swarms/handoff.lock"))?;
    draining.try_lock()?;
    let mut pending = Box::pin(resume(grant.expose(), "logical-turn").send());
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(200), &mut pending)
            .await
            .is_err()
    );
    assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
    drop(draining);
    let result = tokio::time::timeout(std::time::Duration::from_secs(120), pending).await??;
    let text = result.text().await?;
    assert!(text.contains("done after"), "{text}");
    assert_eq!(
        resume(grant.expose(), "logical-turn")
            .send()
            .await?
            .status(),
        409
    );
    assert_eq!(provider.calls.load(Ordering::SeqCst), 2);
    assert_eq!(std::fs::read_to_string(path)?, "must not overwrite");
    let transcript: Value = serde_json::from_slice(&std::fs::read(
        root.path()
            .join("tenants/rolling-test/sessions/handoff.json"),
    )?)?;
    assert_eq!(transcript["turns"].as_array().unwrap().len(), 1);
    let history = transcript["context"]["history"].to_string();
    assert_eq!(
        history.matches("call_write_1").count(),
        2,
        "one tool use and one result: {history}"
    );
    assert_eq!(history.matches("create the marker once").count(), 1);
    worker.abort();
    remote_exec::unregister_session_worker(&scoped).await;
    Ok(())
}

// Purpose: Test account reservations and in-place renewal through a live gateway, and hold the gateway test process helper.
// Invariants: Each gateway test runs in a child process with its own home and proxy settings.
// Outbound module/file tree:
// crates/jcode-app-core/src/serverless_runtime/live_routes_tests.rs
// ├── crates/jcode-app-core/src/serverless_runtime.rs
// ├── crates/jcode-app-core/src/serverless_runtime/live_routes_tests/account_selection.rs
// ├── crates/jcode-app-core/src/serverless_runtime/live_routes_tests/api_fallback.rs
// ├── crates/jcode-app-core/src/serverless_runtime_part_01_tests.rs
// ├── crates/jcode-app-core/src/serverless_runtime_tests.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-serverless/src/auth_proxy.rs
// ├── crates/jcode-serverless/src/gateway.rs
// ├── crates/jcode-serverless/src/lib.rs
// ├── external: reqwest [test]
// ├── external: serde_json [test]
// ├── external: sha2 [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// ├── external: tokio [test]
// └── external: uuid [test]
use super::*;
use jcode_serverless::TenantStore;
use sha2::{Digest, Sha256};

#[path = "live_routes_tests/account_selection.rs"]
mod account_selection;
#[path = "live_routes_tests/api_fallback.rs"]
mod api_fallback;

// Probe the gateway's v1 account locks from a separate file description.
// Empty markers survive the turn, so their presence alone proves nothing.
fn assert_reservations(store: &TenantStore, expected: &[&str]) -> Result<()> {
    let provider = "anthropic";
    for key in ["claude:a", "claude:b", "claude:c"] {
        let mut hash = Sha256::new();
        hash.update((provider.len() as u64).to_be_bytes());
        hash.update(provider);
        hash.update(key);
        let marker = format!("routing/live-accounts-v1/{:x}", hash.finalize());
        let file = store.scoped_lock_file(marker)?;
        let held = match file.try_lock() {
            Ok(()) => false,
            Err(std::fs::TryLockError::WouldBlock) => true,
            Err(std::fs::TryLockError::Error(error)) => return Err(error.into()),
        };
        assert_eq!(held, expected.contains(&key), "reservation for {key}");
    }
    Ok(())
}

async fn hosted_mock(
    root: &std::path::Path,
    automatic: bool,
) -> Result<(
    TenantContext,
    ByokTenantProvider,
    tokio::task::JoinHandle<()>,
)> {
    let mut snapshot: serde_json::Value = serde_json::from_str(&routing_response())?;
    let routes = snapshot["routing"]["routes"].as_array_mut().unwrap();
    routes[0]["known_exhausted"] = automatic.into();
    routes[1]["auto_switch"] = automatic.into();
    // An eligible but unused account must not be reserved with the pool.
    routes.push(serde_json::json!({
        "slot": "anthropic#3", "account_key": "claude:c", "provider": "anthropic",
        "priority": 9, "auto_switch": true
    }));
    let (mut provider, server) = byok_mock(vec![
        ("get /v1/vault/routing ", 200, snapshot.to_string()),
        (
            "x-jcode-provider: anthropic#2\r\n",
            200,
            credential(ALTERNATE_SECRET),
        ),
        (
            ALTERNATE_SECRET,
            200,
            r#"{"content":[],"stop_reason":"end_turn"}"#.into(),
        ),
    ])
    .await;
    let ctx = TenantContext::hosted(
        TenantId::remote("native-lease-test")?,
        root,
        provider.proxy_endpoint.clone(),
        &TenantGrantSigner::new(SecretString::new("test-signer")),
        "anthropic",
        60,
    )?;
    provider.vault_routes = ctx.vault_routes().clone();
    provider.set_automatic_account_failover(automatic);
    Ok((ctx, provider, server))
}

#[tokio::test]
async fn manual_pin_reserves_only_the_pin_until_the_last_fork_drops() -> Result<()> {
    let root = tempfile::tempdir()?;
    let (ctx, provider, server) = hosted_mock(root.path(), false).await?;
    let store = ctx.store().clone();
    drop(ctx);
    provider.set_model("claude-oauth@b:claude-sonnet-4-6")?;
    drop(provider.complete(&[], &[], "", None).await?);
    server.await?;
    assert_eq!(provider.serving_account_key().as_deref(), Some("claude:b"));
    assert_reservations(&store, &["claude:b"])?;

    let fork = provider.fork();
    drop(provider);
    assert_reservations(&store, &["claude:b"])?;
    drop(fork);
    assert_reservations(&store, &[])
}

#[tokio::test]
async fn automatic_fork_reserves_exhausted_source_and_serving_alternate() -> Result<()> {
    let root = tempfile::tempdir()?;
    let (ctx, provider, server) = hosted_mock(root.path(), true).await?;
    let store = ctx.store().clone();
    provider.set_model("claude-oauth@a:claude-sonnet-4-6")?;
    let fork = provider.fork();
    drop(fork.complete(&[], &[], "", None).await?);
    server.await?;
    assert_eq!(fork.serving_account_key().as_deref(), Some("claude:b"));
    drop(fork);
    drop(provider);
    // The turn's original clone still needs the source's failover consent.
    assert_reservations(&store, &["claude:a", "claude:b"])?;
    drop(ctx);
    assert_reservations(&store, &[])
}

#[tokio::test]
async fn implicit_pool_reserves_the_primary_even_if_it_was_not_called() -> Result<()> {
    let root = tempfile::tempdir()?;
    let (ctx, provider, server) = hosted_mock(root.path(), true).await?;
    let default_model = provider.model();
    let (accepted, usage, account) = turn_usage::capture(
        "anthropic",
        &default_model,
        provider.complete(&[], &[], "", None),
    )
    .await;
    drop(accepted?);
    server.await?;
    assert_eq!(usage.model, default_model);
    assert_eq!(account.as_deref(), Some("claude:b"));
    assert_eq!(provider.serving_account_key().as_deref(), Some("claude:b"));
    assert_reservations(ctx.store(), &["claude:a", "claude:b"])
}

#[tokio::test]
async fn stale_credential_lookup_cannot_pin_an_absent_account() -> Result<()> {
    let root = tempfile::tempdir()?;
    let (mut provider, server) = byok_mock(vec![(
        "x-jcode-provider: anthropic#2\r\n",
        200,
        credential(ALTERNATE_SECRET),
    )])
    .await;
    let ctx = TenantContext::hosted(
        TenantId::remote("stale-lease-test")?,
        root.path(),
        provider.proxy_endpoint.clone(),
        &TenantGrantSigner::new(SecretString::new("test-signer")),
        "anthropic",
        60,
    )?;
    provider.vault_routes = ctx.vault_routes().clone();
    let manifest: RoutingSnapshot = serde_json::from_str(&routing_response())?;
    let routes = manifest.routing.unwrap().routes;
    let err = provider
        .fetch_route(&routes[1], Some(&routes[0]), Some(0))
        .await
        .err()
        .unwrap();
    assert_eq!(
        err.downcast_ref::<VaultRouteError>(),
        Some(&VaultRouteError::RevisionChanged)
    );
    server.await?;
    assert_reservations(ctx.store(), &[])
}

fn isolated_gateway_test(name: &str) -> Result<bool> {
    // The gateway dependency also starts a public release lookup. Confine
    // reqwest's process-wide proxy settings and the gateway flag to this child.
    const CHILD: &str = "JCODE_TEST_GATEWAY_FALLBACK_CHILD";
    if jcode_env::var_os(CHILD).is_none() {
        let home = tempfile::tempdir()?;
        let sink = std::net::TcpListener::bind("127.0.0.1:0")?;
        let mut child = jcode_env::command(std::env::current_exe()?);
        child.env_clear();
        for key in [
            "PATH",
            "LD_LIBRARY_PATH",
            "DYLD_LIBRARY_PATH",
            "SYSTEMROOT",
            "RUST_MIN_STACK",
        ] {
            if let Some(value) = jcode_env::var_os(key) {
                child.env(key, value);
            }
        }
        let output = child
            .args([name, "--nocapture"])
            .env(CHILD, "1")
            .env("HOME", home.path())
            .env("JCODE_HOME", home.path().join("jcode"))
            .env("JCODE_TEST_SESSION", "1")
            .env("TMPDIR", home.path())
            .env("ALL_PROXY", format!("http://{}", sink.local_addr()?))
            .env("NO_PROXY", "127.0.0.1")
            .current_dir(home.path())
            .output()?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "gateway test failed: {stdout}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        return Ok(false);
    }
    Ok(true)
}

#[tokio::test]
async fn byok_gateway_renews_claude_in_place_before_first_inference() -> Result<()> {
    use jcode_serverless::{
        auth_proxy::GRANT_HEADER,
        gateway::{CAPABILITIES_HEADER, LiveVaultSync, STREAM_TURN_HEADER, TURN_ID_HEADER},
    };
    use serde_json::{Value, json};

    if !isolated_gateway_test("byok_gateway_renews_claude_in_place_before_first_inference")? {
        return Ok(());
    }
    for repaired in [true, false] {
        let storage = tempfile::tempdir()?;
        let mut fresh: Value = serde_json::from_str(&routing_response())?;
        fresh["routing_revision"] = 2.into();
        // The old slot now belongs to another account. Even an automatic
        // selection must resume the interrupted lookup by stable identity.
        fresh["routing"]["routes"][0]["account_key"] = "claude:b".into();
        fresh["routing"]["routes"][1]["account_key"] = "claude:a".into();
        let mut steps = vec![
            ("get /v1/vault/routing ", 200, routing_response()),
            (
                "x-jcode-provider: anthropic\r\n",
                503,
                "credential refresh unavailable".into(),
            ),
            // Confirm this slot still belongs to the requested login, then
            // simulate one poll before the client's sync is visible.
            ("get /v1/vault/routing ", 200, routing_response()),
            ("get /v1/vault/routing ", 200, routing_response()),
            ("get /v1/vault/routing ", 200, fresh.to_string()),
        ];
        if repaired {
            steps.extend([
                (
                    "x-jcode-provider: anthropic#2\r\n",
                    200,
                    json!({"secret": PRIMARY_SECRET, "routing_revision": 2}).to_string(),
                ),
                (
                    "sk-primary-regression-secret|model|claude-opus-5-5",
                    200,
                    json!({"content":[{"type":"text","text":"continued"}]}).to_string(),
                ),
            ]);
        } else {
            steps.push((
                "x-jcode-provider: anthropic#2\r\n",
                503,
                "credential refresh unavailable".into(),
            ));
            steps.push(("get /v1/vault/routing ", 200, fresh.to_string()));
        }
        let (provider, server) = byok_mock(steps).await;
        let endpoint = provider.proxy_endpoint.clone();
        let provider = std::sync::Mutex::new(Some(provider));
        let signer = TenantGrantSigner::new(SecretString::new("renewal-test-key"));
        let grant = signer.issue(&TenantId::remote("renewal-test")?, "anthropic", 600);
        let gateway = start_agent_gateway(
            "127.0.0.1:0".parse()?,
            storage.path().to_owned(),
            endpoint,
            signer,
            Arc::new(move |ctx, _| {
                let mut provider = provider.lock().unwrap().take().expect("only one turn");
                provider.vault_sync = LiveVaultSync::capture();
                provider.vault_routes = ctx.vault_routes().clone();
                Ok(Arc::new(provider))
            }),
        )
        .await?;
        let reply = reqwest::Client::builder()
            .no_proxy()
            // It only ends a hung test: 110 copies at once passed 6 s.
            .timeout(std::time::Duration::from_secs(120))
            .build()?
            .post(format!(
                "http://{}/v1/sessions/renewal/turn",
                gateway.addr()
            ))
            .header(GRANT_HEADER, grant.expose())
            .header(STREAM_TURN_HEADER, "1")
            .header(TURN_ID_HEADER, uuid::Uuid::new_v4().to_string())
            .header(CAPABILITIES_HEADER, "turns.v1,turns.recovery.v1")
            .header("x-jcode-handoff", "v1")
            .json(
                &json!({"provider":"anthropic", "prompt":"continue", "context": {
                    "route": {"model":"claude-opus-5-5", "api_method":"claude-oauth@a"},
                    "allow_account_failover":repaired
                }}),
            )
            .send()
            .await?
            .text()
            .await?;
        let events: Vec<Value> = reply
            .lines()
            .filter_map(|l| l.strip_prefix("data: "))
            .map(serde_json::from_str)
            .collect::<Result<_, _>>()?;
        let syncs: Vec<_> = events
            .iter()
            .filter(|e| e["vault_sync_requested"] == true)
            .collect();
        assert_eq!(syncs.len(), 1, "{reply}");
        assert_eq!(syncs[0]["committed"], true);
        let end = events.last().unwrap();
        let body = end["body"].as_str().unwrap();
        if repaired {
            assert_eq!(end["status"], "200 OK", "{reply}");
            let result: Value = serde_json::from_str(body)?;
            assert_eq!(result["served_account"], "claude:a");
            assert_eq!(result["response"], "continued");
        } else {
            assert_eq!(end["status"], "409 Conflict", "{reply}");
            assert!(
                body.contains("hosted turn not replayable") && body.contains("/login"),
                "{body}"
            );
        }
        assert!(!reply.contains(PRIMARY_SECRET));
        server.await?;
    }
    Ok(())
}

const PRIOR_CLOCK_ID: &str = "call_prior_clock";
const PRIOR_CLOCK_TIME: &str = "2026-12-07T14:20:00+00:00";

pub(super) fn assert_persistent_clock_history(body: &serde_json::Value) {
    use serde_json::json;

    // Inspect every call and receipt, not only the expected ID. A duplicate
    // or an unaliased function_call named clock must fail the comparison.
    let input = body["input"].as_array().unwrap();
    let replay: Vec<_> = input
        .iter()
        .filter(|item| {
            matches!(
                item["type"].as_str(),
                Some("function_call" | "function_call_output" | "configuration_update")
            )
        })
        .collect();
    assert_eq!(
        json!(replay),
        json!([
            {"type":"function_call", "call_id":PRIOR_CLOCK_ID, "name":"jcode_local_clock",
             "arguments":r#"{"action":"curr_time"}"#},
            {"type":"function_call_output", "call_id":PRIOR_CLOCK_ID, "output":PRIOR_CLOCK_TIME},
            {"type":"configuration_update", "reasoning":{"experimental":{"persistent":{"deadline":"24h"}}},
             "tools":{"add":[{"definition":{"type":"clock"}}]}}
        ])
    );
    assert!(body.get("reasoning").is_none());
    assert!(body["tools"].as_array().unwrap().iter().all(|tool| {
        tool["type"] != "clock" && tool["name"] != "clock" && tool["name"] != "jcode_local_clock"
    }));
}

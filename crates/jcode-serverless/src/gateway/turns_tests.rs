// Purpose: Test plain turn replies, quota denial and result lookups, and hold the shared turn fixtures.
// Invariants: Verify transcript safety, executor call counts and settled metrics across failure paths.
// Outbound module/file tree:
// crates/jcode-serverless/src/gateway/turns_tests.rs
// ├── crates/jcode-serverless/src/gateway.rs
// ├── crates/jcode-serverless/src/gateway/handoff.rs
// ├── crates/jcode-serverless/src/gateway/metrics.rs
// ├── crates/jcode-serverless/src/gateway/metrics/host.rs
// ├── crates/jcode-serverless/src/gateway/session_usage.rs
// ├── crates/jcode-serverless/src/gateway/startup.rs
// ├── crates/jcode-serverless/src/gateway/turn_types.rs
// ├── crates/jcode-serverless/src/gateway/turns.rs
// ├── crates/jcode-serverless/src/gateway/turns/checkpoint.rs
// ├── crates/jcode-serverless/src/gateway/turns_tests/recovery.rs
// ├── crates/jcode-serverless/src/gateway/turns_tests/streaming.rs
// ├── crates/jcode-serverless/src/gateway/usage.rs
// ├── crates/jcode-serverless/src/lib.rs
// ├── external: anyhow [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
//! Persistence failures must not erase transcripts, lose checkpoints, or leak active counts.

use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

#[path = "turns_tests/recovery.rs"]
mod recovery;
#[path = "turns_tests/streaming.rs"]
mod streaming;

fn context(root: &std::path::Path) -> TenantContext {
    TenantContext::remote(
        TenantId::remote("test-tenant").unwrap(),
        root,
        "http://127.0.0.1:1",
        SecretString::new("test-grant"),
    )
    .unwrap()
}

fn recovery_metrics(root: &std::path::Path) -> StdMutex<GatewayMetrics> {
    StdMutex::new(GatewayMetrics::new("http://unused".into(), root.to_owned()))
}

fn checkpoint() -> TurnCheckpoint {
    TurnCheckpoint {
        context: None,
        tenant_id: "test-tenant".into(),
        session_id: "session".into(),
        prompt: "retry this turn".into(),
        provider: "anthropic".into(),
        in_flight: true,
        pending_turn_id: Some("original-turn".into()),
        pending_dispatch: Some(uuid::Uuid::new_v4().to_string()),
        updated_at_unix_s: 1,
    }
}

fn successful_executor(calls: Arc<AtomicUsize>) -> TurnExecutor {
    Arc::new(move |_, _, _| {
        calls.fetch_add(1, Ordering::SeqCst);
        Box::pin(async {
            Ok(TurnResult {
                usage: None,
                served_account: None,
                context: None,
                response: "answer".into(),
            })
        })
    })
}

async fn live_turn(
    ctx: TenantContext,
    executor: Option<TurnExecutor>,
) -> (String, Arc<StdMutex<GatewayMetrics>>) {
    live_turn_with(ctx, executor, false).await
}

async fn live_turn_with(
    ctx: TenantContext,
    executor: Option<TurnExecutor>,
    stream_events: bool,
) -> (String, Arc<StdMutex<GatewayMetrics>>) {
    admitted_turn(ctx, executor, stream_events, None, br#"{"prompt":"hello"}"#).await
}

async fn admitted_turn(
    ctx: TenantContext,
    executor: Option<TurnExecutor>,
    stream_events: bool,
    admission: Option<TurnAdmission>,
    body: &'static [u8],
) -> (String, Arc<StdMutex<GatewayMetrics>>) {
    let metrics = Arc::new(StdMutex::new(GatewayMetrics::new(
        "http://unused".into(),
        ctx.store().root().to_path_buf(),
    )));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut client = TcpStream::connect(listener.local_addr().unwrap())
        .await
        .unwrap();
    let (mut server, _) = listener.accept().await.unwrap();
    let task_metrics = metrics.clone();
    let task = tokio::spawn(async move {
        handle_live_turn(
            &mut server,
            &ctx,
            "session",
            body,
            Some("live-turn"),
            None,
            None,
            admission,
            executor,
            None,
            stream_events,
            true,
            false,
            Default::default(),
            task_metrics,
        )
        .await
        .unwrap();
    });
    let mut response = String::new();
    client.read_to_string(&mut response).await.unwrap();
    task.await.unwrap();
    (response, metrics)
}

#[tokio::test]
async fn cross_generation_owner_blocks_replay_until_release() {
    let root = tempfile::tempdir().unwrap();
    let ctx = context(root.path());
    let owner = handoff::Lease::acquire(&ctx, "session").unwrap().unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let executor = successful_executor(calls.clone());
    let (response, _) = live_turn_with(ctx.clone(), Some(executor.clone()), true).await;
    assert!(response.starts_with("HTTP/1.1 409"));
    assert!(response.ends_with("session already has an active turn"));
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    drop(owner);
    let (response, _) = live_turn(ctx, Some(executor)).await;
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_held_onboarding_lock_delays_only_its_own_turn() {
    let root = tempfile::tempdir().unwrap();
    let ctx = context(root.path());
    let lock = ctx.store().scoped_lock_file("onboarding.lock").unwrap();
    lock.lock().unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let turn = tokio::spawn(live_turn(ctx, Some(successful_executor(calls.clone()))));
    // The test has one thread. A turn that blocks it would never let this sleep end.
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    lock.unlock().unwrap();
    let (response, _) = turn.await.unwrap();
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
}

#[tokio::test]
async fn broken_lease_storage_is_not_a_busy_session() {
    let root = tempfile::tempdir().unwrap();
    let ctx = context(root.path());
    ctx.store()
        .write_scoped("handoffs", b"invalid directory")
        .unwrap();
    let (response, _) = live_turn(ctx, None).await;
    assert!(response.starts_with("HTTP/1.1 500"), "{response}");
    assert!(response.ends_with("session lease unavailable"));
}

#[tokio::test]
async fn failed_checkpoint_write_returns_500_without_executing_and_settles_metrics() {
    let root = tempfile::tempdir().unwrap();
    let ctx = context(root.path());
    std::fs::create_dir_all(
        ctx.store()
            .resolve("sessions/session.checkpoint.json")
            .unwrap(),
    )
    .unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let (response, metrics) = live_turn(ctx, Some(successful_executor(calls.clone()))).await;
    assert!(response.starts_with("HTTP/1.1 500"), "{response}");
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    let metrics = metrics.lock().unwrap();
    assert_eq!(metrics.active_turns, 0);
    assert_eq!(metrics.failed_turns, 1);
    assert!(!metrics.recent_turns[0].ok);
}

#[tokio::test]
async fn anthropic_byok_rate_limit_returns_429_preserves_error_and_settles_metrics() {
    const UPSTREAM_ERROR: &str = "Anthropic BYOK error (429 Too Many Requests): This request would exceed your account's rate limit";
    let root = tempfile::tempdir().unwrap();
    let ctx = context(root.path());
    let executor: TurnExecutor =
        Arc::new(|_, _, _| Box::pin(async { Err(anyhow::anyhow!(UPSTREAM_ERROR)) }));

    let (response, metrics) = live_turn(ctx, Some(executor)).await;
    let (headers, body) = response.split_once("\r\n\r\n").unwrap();
    assert!(
        headers.starts_with("HTTP/1.1 429 Too Many Requests\r\n"),
        "{response}"
    );
    assert!(body.contains(UPSTREAM_ERROR), "{body}");
    let metrics = metrics.lock().unwrap();
    assert_eq!(metrics.active_turns, 0);
    assert_eq!(metrics.total_turns, 1);
    assert_eq!(metrics.failed_turns, 1);
    assert_eq!(metrics.recent_turns.len(), 1);
    assert!(!metrics.recent_turns[0].ok);
    assert_eq!(metrics.recent_turns[0].status, "429 Too Many Requests");
    assert!(scan_inflight_checkpoints(root.path()).is_empty());
}

#[tokio::test]
async fn only_an_unambiguous_missing_worker_slot_is_a_setup_conflict() {
    const OLD: &str = "No tokens/providers left: no usable provider right now. Anthropic/OpenAI usage may be exhausted and GitHub Copilot is not authenticated or currently unavailable. Details: Anthropic: not configured Use `/usage` to check limits and `/login <provider>` to re-authenticate.";
    let root = tempfile::tempdir().unwrap();
    for message in [OLD, jcode_provider_core::failover::MISSING_PROVIDER] {
        let wrapped = anyhow::anyhow!("{message}").context("hosted turn not replayable");
        assert!(!missing_worker_login(&wrapped));
        for stream in [false, true] {
            let executor: TurnExecutor =
                Arc::new(move |_, _, _| Box::pin(async move { anyhow::bail!("{message}") }));
            let (wire, metrics) = admitted_turn(
                context(root.path()),
                Some(executor),
                stream,
                None,
                br#"{"prompt":"hello","provider":"worker"}"#,
            )
            .await;
            assert!(wire.contains("409 Conflict"), "{wire}");
            assert!(wire.contains("/login") && wire.contains("/model"), "{wire}");
            assert!(!wire.contains("exhausted"));
            let metrics = metrics.lock().unwrap();
            assert_eq!(metrics.recent_turns[0].status, "409 Conflict");
            assert_eq!(metrics.total_turns, 1);
            assert_eq!(metrics.active_turns, 0);
            assert!(scan_inflight_checkpoints(root.path()).is_empty());
        }
    }
    let mixed = OLD.replace("Details: ", "Details: OpenAI: usage limit reached | ");
    let error = anyhow::anyhow!(mixed);
    assert!(!missing_worker_login(&error));
    assert_eq!(upstream_failure_status(&error), "429 Too Many Requests");
    let native: TurnExecutor = Arc::new(|_, _, _| Box::pin(async { anyhow::bail!(OLD) }));
    let (wire, _) = live_turn(context(root.path()), Some(native)).await;
    assert!(wire.starts_with("HTTP/1.1 502"));
}

#[tokio::test]
async fn missing_vault_account_is_recorded_only_in_admin_session_usage() {
    let root = tempfile::tempdir().unwrap();
    let ctx = context(root.path());
    let executor: TurnExecutor = Arc::new(|_, _, _| {
        Box::pin(async {
            anyhow::bail!(
                "token=test-secret: selected serverless account is not in the uploaded vault"
            )
        })
    });
    let (response, metrics) = live_turn(ctx, Some(executor)).await;
    assert!(response.starts_with("HTTP/1.1 409"));
    let metrics = metrics.lock().unwrap();
    assert_eq!(
        metrics.session_usage.snapshot(true)[0].prompt_count,
        Some(1)
    );
    let error = metrics.session_usage.snapshot(true)[0]
        .last_error
        .clone()
        .unwrap();
    assert_eq!(
        error.message,
        "409: [redacted] selected serverless account is not in the uploaded vault"
    );
    assert!(error.at_unix_s <= now_unix_s());
    assert!(
        metrics.session_usage.snapshot(false)[0]
            .last_error
            .is_none()
    );
}

#[tokio::test]
async fn proxy_connection_failure_returns_502_and_settles_metrics() {
    let root = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    drop(listener);
    let ctx = TenantContext::remote(
        TenantId::remote("test-tenant").unwrap(),
        root.path(),
        format!("http://{address}"),
        SecretString::new("test-grant"),
    )
    .unwrap();
    let (response, metrics) = live_turn(ctx, None).await;
    assert!(response.starts_with("HTTP/1.1 502"), "{response}");
    let metrics = metrics.lock().unwrap();
    assert_eq!(metrics.active_turns, 0);
    assert_eq!(metrics.failed_turns, 1);
    assert!(scan_inflight_checkpoints(root.path()).is_empty());
}

#[tokio::test]
async fn exhausted_hours_returns_structured_402_without_invoking_executor_or_recovery() {
    let root = tempfile::tempdir().unwrap();
    let ctx = context(root.path());
    let calls = Arc::new(AtomicUsize::new(0));
    let executor = successful_executor(calls.clone());
    let (first, _) = live_turn(ctx.clone(), Some(executor.clone())).await;
    assert!(first.starts_with("HTTP/1.1 200"), "{first}");
    let path = ctx.store().root().join("serverless-usage/usage.json");
    let mut ledger: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    ledger["used_ms"] = serde_json::json!(180_000_000);
    std::fs::write(&path, serde_json::to_vec(&ledger).unwrap()).unwrap();
    calls.store(0, Ordering::SeqCst);
    let (response, metrics) = live_turn(ctx.clone(), Some(executor.clone())).await;
    let (head, body) = response.split_once("\r\n\r\n").unwrap();
    assert!(
        head.starts_with("HTTP/1.1 402 Payment Required"),
        "{response}"
    );
    assert!(head.contains("application/json"), "{head}");
    let body: serde_json::Value = serde_json::from_str(body).unwrap();
    assert_eq!(body["code"], "serverless_hours_exhausted");
    assert_eq!(body["used_seconds"], 180_000.0);
    assert_eq!(body["limit_seconds"], 180_000.0);
    assert_eq!(body["remaining_seconds"], 0.0);
    assert_eq!(body["upgrade_url"], "https://jcode.sh/pricing");
    assert!(body["reset_at_unix_s"].as_u64().unwrap() > now_unix_s());
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert_eq!(metrics.lock().unwrap().active_turns, 0);
    assert!(scan_inflight_checkpoints(root.path()).is_empty());
    let cp = checkpoint();
    store_checkpoint(&ctx, &cp).unwrap();
    let error = resume_checkpoint(ctx, cp, &executor, None, &recovery_metrics(root.path()))
        .await
        .unwrap_err();
    assert!(
        error
            .downcast_ref::<super::super::usage::Exhausted>()
            .is_some()
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn plain_receipt_persists_only_safe_native_models_and_clears_stale_metadata() {
    let root = tempfile::tempdir().unwrap();
    let ctx = context(root.path());
    for (model, expected) in [
        ("claude-actual", Some("claude-actual")),
        ("bad\nmodel", None),
    ] {
        let executor: TurnExecutor = Arc::new(move |_, _, _| {
            Box::pin(async move {
                Ok(TurnResult {
                    response: "reply".into(),
                    context: None,
                    served_account: Some("claude:work".into()),
                    usage: Some(TurnUsage {
                        response_usage: None,
                        model: model.into(),
                        tokens: None,
                        input_tokens: None,
                        output_tokens: None,
                        api_cost_usd: None,
                        execution_env: Some("private".into()),
                        execution_env_local: None,
                    }),
                })
            })
        });
        let (response, _) = live_turn(ctx.clone(), Some(executor)).await;
        let (headers, body) = response.split_once("\r\n\r\n").unwrap();
        assert!(headers.starts_with("HTTP/1.1 200"), "{response}");
        let body: serde_json::Value = serde_json::from_str(body).unwrap();
        assert_eq!(body.get("served_model").and_then(|v| v.as_str()), expected);
        assert_eq!(body["served_account"], "claude:work");
        assert!(body.get("usage").is_none() && !response.contains("private"));
        let saved = load_transcript(&ctx, "session").unwrap();
        assert_eq!(saved.last_served_model.as_deref(), expected);
    }
    assert!(receipt_model("worker", "gpt-client-supplied").is_none());
}

#[tokio::test]
async fn result_lookup_only_returns_the_exact_committed_turn() {
    let root = tempfile::tempdir().unwrap();
    let ctx = context(root.path());
    let calls = Arc::new(AtomicUsize::new(0));
    let (response, metrics) = live_turn_with(
        context(root.path()),
        Some(successful_executor(calls.clone())),
        true,
    )
    .await;
    assert!(response.contains("X-Jcode-Turn-Result: v1"));
    for (session, id, status) in [
        ("session", "live-turn", 200),
        ("session", "other", 404),
        ("other", "live-turn", 404),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut client = TcpStream::connect(listener.local_addr().unwrap())
            .await
            .unwrap();
        let (mut server, _) = listener.accept().await.unwrap();
        handle_result(
            &mut server,
            &ctx,
            "GET",
            session,
            id,
            Default::default(),
            &metrics,
        )
        .await
        .unwrap();
        drop(server);
        let mut wire = String::new();
        client.read_to_string(&mut wire).await.unwrap();
        assert!(wire.starts_with(&format!("HTTP/1.1 {status} ")), "{wire}");
        assert_eq!(wire.contains("answer"), status == 200);
    }
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

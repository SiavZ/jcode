// Purpose: Exercise starting markers, canary and hosted reload requests and shutdown signal renames.
// Invariants: Deliver reload requests without waiting on a busy agent or publishing premature hosted restart notifications.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_session_tests/reload_signals.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/server/client_session.rs
// ├── crates/jcode-app-core/src/server/client_session/reload_request.rs
// ├── crates/jcode-app-core/src/server/client_session_tests.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/reload.rs
// ├── crates/jcode-app-core/src/server/reload_state.rs
// ├── crates/jcode-app-core/src/server/session_reload_signals.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/serverless_client.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/turn_cancel_registry.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/runtime_activity.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-build-meta/src/lib.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: anyhow [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

use anyhow::{Result, anyhow};

#[test]
fn mark_remote_reload_started_writes_starting_marker() -> Result<()> {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().map_err(|e| anyhow!(e))?;
    let prev_runtime = jcode_env::var_os("JCODE_RUNTIME_DIR");
    crate::env::set_var("JCODE_RUNTIME_DIR", temp.path());

    mark_remote_reload_started("reload-test");

    let state = crate::server::recent_reload_state(std::time::Duration::from_secs(5))
        .ok_or_else(|| anyhow!("reload state should exist"))?;
    assert_eq!(state.request_id, "reload-test");
    assert_eq!(state.phase, crate::server::ReloadPhase::Starting);

    crate::server::clear_reload_marker();
    if let Some(prev_runtime) = prev_runtime {
        crate::env::set_var("JCODE_RUNTIME_DIR", prev_runtime);
    } else {
        crate::env::remove_var("JCODE_RUNTIME_DIR");
    }
    Ok(())
}

#[test]
fn handle_reload_queues_signal_for_canary_session() -> Result<()> {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().map_err(|e| anyhow!(e))?;
    let _test = jcode_env::EnvVarGuard::set("JCODE_TEST_SESSION", "1");
    let prev_runtime = jcode_env::var_os("JCODE_RUNTIME_DIR");
    crate::env::set_var("JCODE_RUNTIME_DIR", temp.path());

    let rt = tokio::runtime::Runtime::new().map_err(|e| anyhow!(e))?;
    rt.block_on(async {
        let mut rx = crate::server::subscribe_reload_signal_for_tests();
        let provider: Arc<dyn Provider> = Arc::new(MockProvider);
        let registry = Registry::new(provider.clone()).await;
        let mut agent = build_test_agent(provider, registry, Vec::new());
        agent.set_canary("self-dev");
        let agent = Arc::new(Mutex::new(agent));
        let (tx, mut events) = mpsc::unbounded_channel::<ServerEvent>();
        let (peer_tx, mut peer_events) = mpsc::unbounded_channel::<ServerEvent>();
        let now = Instant::now();
        let swarm_members = Arc::new(RwLock::new(HashMap::from([
            (
                "session_test_reload".to_string(),
                SwarmMember {
                    session_id: "session_test_reload".to_string(),
                    event_tx: tx.clone(),
                    event_txs: HashMap::from([("conn-trigger".to_string(), tx.clone())]),
                    working_dir: None,
                    swarm_id: None,
                    swarm_enabled: false,
                    status: "ready".to_string(),
                    detail: None,
                    task_label: None,
                    friendly_name: Some("trigger".to_string()),
                    report_back_to_session_id: None,
                    latest_completion_report: None,
                    role: "agent".to_string(),
                    joined_at: now,
                    last_status_change: now,
                    is_headless: false,
                    output_tail: None,
                    todo_progress: None,
                    todo_items: Vec::new(),
                    runtime: crate::protocol::SwarmMemberRuntime::default(),
                },
            ),
            (
                "session_peer".to_string(),
                SwarmMember {
                    session_id: "session_peer".to_string(),
                    event_tx: peer_tx.clone(),
                    event_txs: HashMap::from([("conn-peer".to_string(), peer_tx.clone())]),
                    working_dir: None,
                    swarm_id: None,
                    swarm_enabled: false,
                    status: "ready".to_string(),
                    detail: None,
                    task_label: None,
                    friendly_name: Some("peer".to_string()),
                    report_back_to_session_id: None,
                    latest_completion_report: None,
                    role: "agent".to_string(),
                    joined_at: now,
                    last_status_change: now,
                    is_headless: false,
                    output_tail: None,
                    todo_progress: None,
                    todo_items: Vec::new(),
                    runtime: crate::protocol::SwarmMemberRuntime::default(),
                },
            ),
        ])));

        handle_reload(7, true, "session_test_reload", &agent, &swarm_members, &tx).await;

        let reloading = events
            .recv()
            .await
            .ok_or_else(|| anyhow!("reloading event"))?;
        assert!(matches!(reloading, ServerEvent::Reloading { .. }));
        let peer_reloading = peer_events
            .recv()
            .await
            .ok_or_else(|| anyhow!("peer reloading event"))?;
        assert!(matches!(peer_reloading, ServerEvent::Reloading { .. }));
        let done = events.recv().await.ok_or_else(|| anyhow!("done event"))?;
        assert!(matches!(done, ServerEvent::Done { id: 7 }));

        tokio::time::timeout(std::time::Duration::from_secs(1), rx.changed())
            .await
            .map_err(|_| anyhow!("reload signal timeout"))?
            .map_err(|e| anyhow!("reload signal should be delivered: {e}"))?;
        let signal = rx
            .borrow_and_update()
            .clone()
            .ok_or_else(|| anyhow!("reload signal payload should exist"))?;
        assert_eq!(
            signal.triggering_session.as_deref(),
            Some("session_test_reload")
        );
        assert!(signal.prefer_selfdev_binary);
        assert_eq!(signal.hash, jcode_build_meta::git_hash());

        let state = crate::server::recent_reload_state(std::time::Duration::from_secs(5))
            .ok_or_else(|| anyhow!("reload state should exist"))?;
        assert_eq!(state.phase, crate::server::ReloadPhase::Starting);
        Ok::<_, anyhow::Error>(())
    })?;

    crate::server::clear_reload_marker();
    if let Some(prev_runtime) = prev_runtime {
        crate::env::set_var("JCODE_RUNTIME_DIR", prev_runtime);
    } else {
        crate::env::remove_var("JCODE_RUNTIME_DIR");
    }
    Ok(())
}

#[tokio::test]
async fn hosted_reload_waits_for_background_activity_without_publishing_starting() -> Result<()> {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::tempdir()?;
    let _runtime = jcode_env::EnvVarGuard::set("JCODE_RUNTIME_DIR", temp.path());
    let _hosted = jcode_env::EnvVarGuard::set(
        crate::serverless_client::SERVERLESS_RUNTIME_ENV,
        "serverless",
    );
    let gate = crate::runtime_activity::global();
    let session = "session_test_reload";
    // Dispatch holds its own reservation. A background worker can outlive
    // the model turn and has no entry in the turn cancellation registry.
    let _request = gate.try_enter_session(session)?;
    let worker = gate.try_enter_global()?;
    let mut signals = crate::server::subscribe_reload_signal_for_tests();
    signals.borrow_and_update();
    let agent = Arc::new(Mutex::new(build_test_agent(
        Arc::new(MockProvider),
        Registry::empty(),
        vec![pending_user_message()],
    )));
    let (tx, mut events) = mpsc::unbounded_channel();
    let mut member = test_swarm_member(session, "ready");
    member.event_txs.insert("conn".into(), tx.clone());
    let members = Arc::new(RwLock::new(HashMap::from([(session.into(), member)])));

    handle_reload(13, true, session, &agent, &members, &tx).await;
    assert!(signals.has_changed()?);
    assert!(!crate::server::reload_marker_exists());
    assert!(!restored_session_was_interrupted(
        session,
        &crate::session::SessionStatus::Closed,
        &*agent.lock().await,
    ));
    assert!(
        matches!(events.try_recv()?, ServerEvent::ReloadProgress { step, .. } if step == "deferred")
    );
    assert!(matches!(events.try_recv()?, ServerEvent::Done { id: 13 }));
    assert!(events.try_recv().is_err());
    assert!(gate.try_enter_session("peer").is_ok());

    // Even an apparently idle request cannot publish Starting on behalf of
    // the listener: a peer could start work before it acquires the idle gate.
    drop(worker);
    handle_reload(14, true, session, &agent, &members, &tx).await;
    assert!(!crate::server::reload_marker_exists());
    while let Ok(event) = events.try_recv() {
        assert!(!matches!(event, ServerEvent::Reloading { .. }));
    }
    Ok(())
}

#[tokio::test]
async fn forced_peer_reload_queues_without_interrupting_hosted_turn() -> Result<()> {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::tempdir()?;
    let _runtime = jcode_env::EnvVarGuard::set("JCODE_RUNTIME_DIR", temp.path());
    let _hosted = jcode_env::EnvVarGuard::set(
        crate::serverless_client::SERVERLESS_RUNTIME_ENV,
        "serverless",
    );
    let mut signals = crate::server::subscribe_reload_signal_for_tests();
    signals.borrow_and_update();
    let interrupt = InterruptSignal::new();
    // The active peer need not be present in this window's swarm snapshot.
    let _peer = crate::turn_cancel_registry::register_active_turn("hosted-peer", interrupt.clone());
    let agent = Arc::new(Mutex::new(build_test_agent(
        Arc::new(MockProvider),
        Registry::empty(),
        Vec::new(),
    )));
    let _busy = agent.lock().await;
    let (tx, mut events) = mpsc::unbounded_channel();
    let members = Arc::new(RwLock::new(HashMap::new()));
    tokio::time::timeout(
        std::time::Duration::from_secs(1),
        handle_reload(12, true, "initiator", &agent, &members, &tx),
    )
    .await?;
    assert!(
        matches!(events.try_recv()?, ServerEvent::ReloadProgress { step, .. } if step == "deferred")
    );
    assert!(matches!(events.try_recv()?, ServerEvent::Done { id: 12 }));
    assert!(events.try_recv().is_err());
    assert!(!crate::server::reload_marker_exists());
    assert!(!interrupt.is_set());
    assert!(signals.has_changed()?);
    assert_eq!(
        signals
            .borrow()
            .as_ref()
            .unwrap()
            .triggering_session
            .as_deref(),
        Some("initiator")
    );
    Ok(())
}

#[tokio::test]
async fn handle_reload_does_not_wait_for_busy_agent_lock() -> Result<()> {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().map_err(|e| anyhow!(e))?;
    let _test = jcode_env::EnvVarGuard::set("JCODE_TEST_SESSION", "1");
    let prev_runtime = jcode_env::var_os("JCODE_RUNTIME_DIR");
    crate::env::set_var("JCODE_RUNTIME_DIR", temp.path());
    let mut rx = crate::server::subscribe_reload_signal_for_tests();

    let provider: Arc<dyn Provider> = Arc::new(MockProvider);
    let registry = Registry::new(provider.clone()).await;
    let agent = build_test_agent(provider, registry, Vec::new());
    let agent = Arc::new(Mutex::new(agent));
    let busy_agent_lock = agent.lock().await;

    let (tx, mut events) = mpsc::unbounded_channel::<ServerEvent>();
    let swarm_members = Arc::new(RwLock::new(HashMap::new()));

    tokio::time::timeout(
        std::time::Duration::from_millis(100),
        handle_reload(
            11,
            true,
            "session_fallback_reload",
            &agent,
            &swarm_members,
            &tx,
        ),
    )
    .await
    .map_err(|_| anyhow!("handle_reload waited for a busy agent lock"))?;

    let reloading = events
        .recv()
        .await
        .ok_or_else(|| anyhow!("reloading event"))?;
    assert!(matches!(reloading, ServerEvent::Reloading { .. }));
    let done = events.recv().await.ok_or_else(|| anyhow!("done event"))?;
    assert!(matches!(done, ServerEvent::Done { id: 11 }));

    tokio::time::timeout(std::time::Duration::from_secs(1), rx.changed())
        .await
        .map_err(|_| anyhow!("reload signal timeout"))?
        .map_err(|e| anyhow!("reload signal should be delivered: {e}"))?;
    let signal = rx
        .borrow_and_update()
        .clone()
        .ok_or_else(|| anyhow!("reload signal payload should exist"))?;
    assert_eq!(
        signal.triggering_session.as_deref(),
        Some("session_fallback_reload")
    );
    assert!(
        !signal.prefer_selfdev_binary,
        "busy fallback must not wait for canary state"
    );

    drop(busy_agent_lock);
    crate::server::clear_reload_marker();
    if let Some(prev_runtime) = prev_runtime {
        crate::env::set_var("JCODE_RUNTIME_DIR", prev_runtime);
    } else {
        crate::env::remove_var("JCODE_RUNTIME_DIR");
    }
    Ok(())
}

#[tokio::test]
async fn rename_shutdown_signal_moves_registration_to_restored_session() -> Result<()> {
    let signal = InterruptSignal::new();
    let shutdown_signals = Arc::new(RwLock::new(HashMap::from([(
        "session_old".to_string(),
        signal.clone(),
    )])));

    rename_shutdown_signal(&shutdown_signals, "session_old", "session_restored").await;

    let signals = shutdown_signals.read().await;
    assert!(!signals.contains_key("session_old"));
    let renamed = signals
        .get("session_restored")
        .ok_or_else(|| anyhow!("restored session should retain shutdown signal"))?;
    renamed.fire();
    assert!(signal.is_set());
    Ok(())
}

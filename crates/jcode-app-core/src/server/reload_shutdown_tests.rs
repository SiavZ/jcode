// Purpose: Check shutdown progress under unrelated status updates, member departure and partial timeout.
// Invariants: Release a pending session only on a relevant transition or expiry of the shared deadline.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/reload_shutdown_tests.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/server/reload_shutdown.rs
// ├── crates/jcode-app-core/src/server/reload_tests.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn graceful_shutdown_sessions_waits_until_target_status_change_arrives() {
    let sessions = Arc::new(crate::server::session_manager::SessionManager::from_agents(
        HashMap::new(),
    ));
    let swarm_members = Arc::new(RwLock::new(HashMap::from([(
        "target".to_string(),
        member("target", "running"),
    )])));
    let signal = InterruptSignal::new();
    let shutdown_signals = Arc::new(RwLock::new(HashMap::from([(
        "target".to_string(),
        signal.clone(),
    )])));
    let (swarm_event_tx, _) = broadcast::channel(8);

    let mut waiter = tokio::spawn({
        let sessions = sessions.clone();
        let swarm_members = swarm_members.clone();
        let shutdown_signals = shutdown_signals.clone();
        let swarm_event_tx = swarm_event_tx.clone();
        async move {
            graceful_shutdown_sessions(
                "test-reload",
                &sessions,
                &swarm_members,
                &shutdown_signals,
                &swarm_event_tx,
                None,
            )
            .await;
        }
    });

    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert!(
        signal.is_set(),
        "running target should be interrupted promptly"
    );
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(50), &mut waiter)
            .await
            .is_err(),
        "reload shutdown should stay pending until target leaves running"
    );

    {
        let mut members = swarm_members.write().await;
        set_member_status(&mut members, "target", "ready");
    }
    let _ = swarm_event_tx.send(SwarmEvent {
        id: 1,
        session_id: "target".to_string(),
        session_name: None,
        swarm_id: None,
        event: SwarmEventType::StatusChange {
            old_status: "running".to_string(),
            new_status: "ready".to_string(),
        },
        timestamp: Instant::now(),
        absolute_time: std::time::SystemTime::now(),
    });

    tokio::time::timeout(std::time::Duration::from_secs(1), waiter)
        .await
        .expect("waiter should complete after target checkpoint")
        .expect("waiter task should succeed");
}

#[tokio::test]
async fn graceful_shutdown_sessions_ignores_unrelated_events_until_target_leaves() {
    let sessions = Arc::new(crate::server::session_manager::SessionManager::from_agents(
        HashMap::new(),
    ));
    let swarm_members = Arc::new(RwLock::new(HashMap::from([
        ("target".to_string(), member("target", "running")),
        ("other".to_string(), member("other", "running")),
    ])));
    let signal = InterruptSignal::new();
    let shutdown_signals = Arc::new(RwLock::new(HashMap::from([("target".to_string(), signal)])));
    let (swarm_event_tx, _) = broadcast::channel(8);

    let mut waiter = tokio::spawn({
        let sessions = sessions.clone();
        let swarm_members = swarm_members.clone();
        let shutdown_signals = shutdown_signals.clone();
        let swarm_event_tx = swarm_event_tx.clone();
        async move {
            graceful_shutdown_sessions(
                "test-reload",
                &sessions,
                &swarm_members,
                &shutdown_signals,
                &swarm_event_tx,
                None,
            )
            .await;
        }
    });

    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    {
        let mut members = swarm_members.write().await;
        set_member_status(&mut members, "other", "ready");
    }
    let _ = swarm_event_tx.send(SwarmEvent {
        id: 1,
        session_id: "other".to_string(),
        session_name: None,
        swarm_id: None,
        event: SwarmEventType::StatusChange {
            old_status: "running".to_string(),
            new_status: "ready".to_string(),
        },
        timestamp: Instant::now(),
        absolute_time: std::time::SystemTime::now(),
    });

    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(50), &mut waiter)
            .await
            .is_err(),
        "unrelated status changes should not unblock reload shutdown"
    );

    {
        let mut members = swarm_members.write().await;
        set_member_status(&mut members, "target", "stopped");
    }
    let _ = swarm_event_tx.send(SwarmEvent {
        id: 2,
        session_id: "target".to_string(),
        session_name: None,
        swarm_id: None,
        event: SwarmEventType::StatusChange {
            old_status: "running".to_string(),
            new_status: "stopped".to_string(),
        },
        timestamp: Instant::now(),
        absolute_time: std::time::SystemTime::now(),
    });

    tokio::time::timeout(std::time::Duration::from_secs(1), waiter)
        .await
        .expect("waiter should complete after target transition")
        .expect("waiter task should succeed");
}

#[tokio::test]
async fn graceful_shutdown_sessions_treats_member_left_as_unblocked() {
    let sessions = Arc::new(crate::server::session_manager::SessionManager::from_agents(
        HashMap::new(),
    ));
    let swarm_members = Arc::new(RwLock::new(HashMap::from([(
        "target".to_string(),
        member("target", "running"),
    )])));
    let signal = InterruptSignal::new();
    let shutdown_signals = Arc::new(RwLock::new(HashMap::from([("target".to_string(), signal)])));
    let (swarm_event_tx, _) = broadcast::channel(8);

    let waiter = tokio::spawn({
        let sessions = sessions.clone();
        let swarm_members = swarm_members.clone();
        let shutdown_signals = shutdown_signals.clone();
        let swarm_event_tx = swarm_event_tx.clone();
        async move {
            graceful_shutdown_sessions(
                "test-reload",
                &sessions,
                &swarm_members,
                &shutdown_signals,
                &swarm_event_tx,
                None,
            )
            .await;
        }
    });

    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    {
        let mut members = swarm_members.write().await;
        members.remove("target");
    }
    let _ = swarm_event_tx.send(SwarmEvent {
        id: 1,
        session_id: "target".to_string(),
        session_name: None,
        swarm_id: None,
        event: SwarmEventType::MemberChange {
            action: "left".to_string(),
        },
        timestamp: Instant::now(),
        absolute_time: std::time::SystemTime::now(),
    });

    tokio::time::timeout(std::time::Duration::from_secs(1), waiter)
        .await
        .expect("waiter should complete after member leaves")
        .expect("waiter task should succeed");
}

#[tokio::test]
async fn graceful_shutdown_sessions_times_out_and_proceeds() {
    let sessions = Arc::new(crate::server::session_manager::SessionManager::from_agents(
        HashMap::new(),
    ));
    let swarm_members = Arc::new(RwLock::new(HashMap::from([(
        "target".to_string(),
        member("target", "running"),
    )])));
    let signal = InterruptSignal::new();
    let shutdown_signals = Arc::new(RwLock::new(HashMap::from([(
        "target".to_string(),
        signal.clone(),
    )])));
    let (swarm_event_tx, _) = broadcast::channel(8);

    let started = Instant::now();
    graceful_shutdown_sessions_with_timeout(
        "test-reload",
        &sessions,
        &swarm_members,
        &shutdown_signals,
        &swarm_event_tx,
        std::time::Duration::from_millis(50),
        None,
    )
    .await;

    assert!(
        signal.is_set(),
        "running target should still be signaled promptly"
    );
    assert!(
        started.elapsed() >= std::time::Duration::from_millis(50)
            && started.elapsed() < std::time::Duration::from_millis(250),
        "graceful shutdown should honor the timeout instead of waiting indefinitely"
    );
}

#[tokio::test]
async fn graceful_shutdown_sessions_times_out_on_partial_checkpoint() {
    // One watched session checkpoints, the other never does. The wait must
    // still terminate at the timeout instead of blocking on the laggard.
    let sessions = Arc::new(crate::server::session_manager::SessionManager::from_agents(
        HashMap::new(),
    ));
    let swarm_members = Arc::new(RwLock::new(HashMap::from([
        ("fast".to_string(), member("fast", "running")),
        ("slow".to_string(), member("slow", "running")),
    ])));
    let fast_signal = InterruptSignal::new();
    let slow_signal = InterruptSignal::new();
    let shutdown_signals = Arc::new(RwLock::new(HashMap::from([
        ("fast".to_string(), fast_signal.clone()),
        ("slow".to_string(), slow_signal.clone()),
    ])));
    let (swarm_event_tx, _) = broadcast::channel(8);

    let swarm_members_for_task = swarm_members.clone();
    let swarm_event_tx_for_task = swarm_event_tx.clone();
    let checkpoint_task = tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        {
            let mut members = swarm_members_for_task.write().await;
            set_member_status(&mut members, "fast", "ready");
        }
        let _ = swarm_event_tx_for_task.send(SwarmEvent {
            id: 1,
            session_id: "fast".to_string(),
            session_name: None,
            swarm_id: None,
            event: SwarmEventType::StatusChange {
                old_status: "running".to_string(),
                new_status: "ready".to_string(),
            },
            timestamp: Instant::now(),
            absolute_time: std::time::SystemTime::now(),
        });
        // "slow" intentionally never leaves running.
    });

    let started = Instant::now();
    graceful_shutdown_sessions_with_timeout(
        "test-reload",
        &sessions,
        &swarm_members,
        &shutdown_signals,
        &swarm_event_tx,
        std::time::Duration::from_millis(120),
        None,
    )
    .await;
    checkpoint_task.await.expect("checkpoint task");

    assert!(fast_signal.is_set() && slow_signal.is_set());
    assert!(
        started.elapsed() >= std::time::Duration::from_millis(120)
            && started.elapsed() < std::time::Duration::from_millis(600),
        "partial checkpoint must still honor the timeout, elapsed={:?}",
        started.elapsed()
    );
    assert_eq!(
        swarm_members.read().await.get("slow").expect("slow").status,
        "running",
        "the laggard session may remain running without blocking reload past the deadline"
    );
}

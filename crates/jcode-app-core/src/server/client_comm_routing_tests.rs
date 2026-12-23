// Purpose: Exercise coordinator reach, descendant-only broadcasts and cross-swarm DMs by label.
// Invariants: Serialize shared label changes and keep unrelated branches out of ordinary broadcasts.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_comm_routing_tests.rs
// ├── crates/jcode-app-core/src/server/client_comm_message.rs
// ├── crates/jcode-app-core/src/server/client_comm_tests.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/swarm_labels.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

/// Broadcasts are subtree-scoped: a non-coordinator sender reaches only the
/// agents it (transitively) spawned, never unrelated peers, while a
/// coordinator retains whole-swarm reach.
#[tokio::test]
async fn comm_broadcast_reaches_only_senders_spawned_subtree() {
    fn member(
        session_id: &str,
        role: &str,
        report_back_to: Option<&str>,
        swarm_id: &str,
    ) -> (SwarmMember, mpsc::UnboundedReceiver<ServerEvent>) {
        let (event_tx, event_rx) = mpsc::unbounded_channel();
        (
            SwarmMember {
                session_id: session_id.to_string(),
                event_tx,
                event_txs: HashMap::new(),
                working_dir: None,
                swarm_id: Some(swarm_id.to_string()),
                swarm_enabled: true,
                status: "ready".to_string(),
                detail: None,
                friendly_name: Some(session_id.to_string()),
                report_back_to_session_id: report_back_to.map(str::to_string),
                latest_completion_report: None,
                role: role.to_string(),
                joined_at: Instant::now(),
                last_status_change: Instant::now(),
                is_headless: true,
                output_tail: None,
                todo_progress: None,
                todo_items: Vec::new(),
                runtime: crate::protocol::SwarmMemberRuntime::default(),
                task_label: None,
            },
            event_rx,
        )
    }

    let swarm_id = "swarm-subtree";
    // Tree: coord (coordinator, root)
    //       sender (root peer) -> child -> grandchild
    //       outsider (root peer, unrelated)
    let (coord, mut coord_rx) = member("coord", "coordinator", None, swarm_id);
    let (sender, _sender_rx) = member("sender", "agent", None, swarm_id);
    let (child, mut child_rx) = member("child", "agent", Some("sender"), swarm_id);
    let (grandchild, mut grandchild_rx) = member("grandchild", "agent", Some("child"), swarm_id);
    let (outsider, mut outsider_rx) = member("outsider", "agent", None, swarm_id);

    let swarm_members = Arc::new(RwLock::new(HashMap::from([
        ("coord".to_string(), coord),
        ("sender".to_string(), sender),
        ("child".to_string(), child),
        ("grandchild".to_string(), grandchild),
        ("outsider".to_string(), outsider),
    ])));
    let swarms_by_id = Arc::new(RwLock::new(HashMap::from([(
        swarm_id.to_string(),
        HashSet::from([
            "coord".to_string(),
            "sender".to_string(),
            "child".to_string(),
            "grandchild".to_string(),
            "outsider".to_string(),
        ]),
    )])));
    let sessions = Arc::new(crate::server::session_manager::SessionManager::from_agents(
        HashMap::new(),
    ));
    let soft_interrupt_queues: SessionInterruptQueues = Arc::new(RwLock::new(HashMap::new()));
    let channel_subscriptions = Arc::new(RwLock::new(HashMap::new()));
    let event_history: Arc<RwLock<std::collections::VecDeque<SwarmEvent>>> =
        Arc::new(RwLock::new(std::collections::VecDeque::new()));
    let event_counter = Arc::new(AtomicU64::new(0));
    let (swarm_event_tx, _) = broadcast::channel(16);
    let client_connections = Arc::new(RwLock::new(HashMap::new()));
    let (client_event_tx, mut client_event_rx) = mpsc::unbounded_channel();

    handle_comm_message(
        1,
        "sender".to_string(),
        "subtree update".to_string(),
        None,
        None,
        None,
        None,
        None,
        None,
        false,
        &client_event_tx,
        &sessions,
        &soft_interrupt_queues,
        &swarm_members,
        &swarms_by_id,
        &channel_subscriptions,
        &event_history,
        &event_counter,
        &swarm_event_tx,
        &client_connections,
    )
    .await;

    match client_event_rx.recv().await.expect("done event") {
        ServerEvent::Done { id } => assert_eq!(id, 1),
        other => panic!("unexpected client event: {:?}", other),
    }

    // Direct child and transitive grandchild both receive the broadcast.
    assert!(matches!(
        child_rx.try_recv(),
        Ok(ServerEvent::Notification { .. })
    ));
    assert!(matches!(
        grandchild_rx.try_recv(),
        Ok(ServerEvent::Notification { .. })
    ));
    // Unrelated root peers and the coordinator do not.
    assert!(outsider_rx.try_recv().is_err());
    assert!(coord_rx.try_recv().is_err());

    // Coordinator broadcast still reaches the whole swarm.
    handle_comm_message(
        2,
        "coord".to_string(),
        "swarm-wide notice".to_string(),
        None,
        None,
        None,
        None,
        None,
        None,
        false,
        &client_event_tx,
        &sessions,
        &soft_interrupt_queues,
        &swarm_members,
        &swarms_by_id,
        &channel_subscriptions,
        &event_history,
        &event_counter,
        &swarm_event_tx,
        &client_connections,
    )
    .await;
    match client_event_rx.recv().await.expect("done event") {
        ServerEvent::Done { id } => assert_eq!(id, 2),
        other => panic!("unexpected client event: {:?}", other),
    }
    assert!(matches!(
        outsider_rx.try_recv(),
        Ok(ServerEvent::Notification { .. })
    ));
    assert!(matches!(
        child_rx.try_recv(),
        Ok(ServerEvent::Notification { .. })
    ));
}

/// Cross-swarm DMs: `to_swarm` resolves a label (or id) of another live
/// swarm. Without `to_session` the DM lands on that swarm's coordinator; with
/// it, on the named agent. Without `to_swarm`, DMs stay swarm-local.
#[tokio::test]
#[allow(clippy::await_holding_lock)] // serializes tests sharing the global swarm label registry
async fn comm_message_cross_swarm_dm_by_label() {
    let _labels_guard = crate::server::swarm_labels::SWARM_LABELS_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    crate::server::swarm_labels::reset_swarm_labels_for_test();

    fn member(
        session_id: &str,
        role: &str,
        swarm_id: &str,
    ) -> (SwarmMember, mpsc::UnboundedReceiver<ServerEvent>) {
        let (event_tx, event_rx) = mpsc::unbounded_channel();
        (
            SwarmMember {
                session_id: session_id.to_string(),
                event_tx,
                event_txs: HashMap::new(),
                working_dir: None,
                swarm_id: Some(swarm_id.to_string()),
                swarm_enabled: true,
                status: "ready".to_string(),
                detail: None,
                friendly_name: Some(session_id.to_string()),
                report_back_to_session_id: None,
                latest_completion_report: None,
                role: role.to_string(),
                joined_at: Instant::now(),
                last_status_change: Instant::now(),
                is_headless: true,
                output_tail: None,
                todo_progress: None,
                todo_items: Vec::new(),
                runtime: crate::protocol::SwarmMemberRuntime::default(),
                task_label: None,
            },
            event_rx,
        )
    }

    let (alpha, _alpha_rx) = member("alpha", "coordinator", "swarm-a");
    let (beta_coord, mut beta_coord_rx) = member("beta-coord", "coordinator", "swarm-b");
    let (beta_worker, mut beta_worker_rx) = member("beta-worker", "agent", "swarm-b");
    let swarm_members = Arc::new(RwLock::new(HashMap::from([
        ("alpha".to_string(), alpha),
        ("beta-coord".to_string(), beta_coord),
        ("beta-worker".to_string(), beta_worker),
    ])));
    let swarms_by_id = Arc::new(RwLock::new(HashMap::from([
        ("swarm-a".to_string(), HashSet::from(["alpha".to_string()])),
        (
            "swarm-b".to_string(),
            HashSet::from(["beta-coord".to_string(), "beta-worker".to_string()]),
        ),
    ])));
    let live: HashSet<String> = ["swarm-a", "swarm-b"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    crate::server::swarm_labels::set_swarm_label("swarm-b", "Backend", &live).unwrap();

    let sessions = Arc::new(crate::server::session_manager::SessionManager::from_agents(
        HashMap::new(),
    ));
    let soft_interrupt_queues: SessionInterruptQueues = Arc::new(RwLock::new(HashMap::new()));
    let channel_subscriptions = Arc::new(RwLock::new(HashMap::new()));
    let event_history: Arc<RwLock<std::collections::VecDeque<SwarmEvent>>> =
        Arc::new(RwLock::new(std::collections::VecDeque::new()));
    let event_counter = Arc::new(AtomicU64::new(0));
    let (swarm_event_tx, _) = broadcast::channel(16);
    let client_connections = Arc::new(RwLock::new(HashMap::new()));
    let (client_event_tx, mut client_event_rx) = mpsc::unbounded_channel();

    macro_rules! send {
        ($id:expr, $to_session:expr, $to_swarm:expr) => {
            handle_comm_message(
                $id,
                "alpha".to_string(),
                "hello from alpha".to_string(),
                $to_session,
                None,
                Some(CommDeliveryMode::Notify),
                None,
                None,
                $to_swarm,
                false,
                &client_event_tx,
                &sessions,
                &soft_interrupt_queues,
                &swarm_members,
                &swarms_by_id,
                &channel_subscriptions,
                &event_history,
                &event_counter,
                &swarm_event_tx,
                &client_connections,
            )
            .await
        };
    }

    // Without to_swarm, a session in another swarm is unreachable.
    send!(1, Some("beta-worker".to_string()), None);
    assert!(matches!(
        client_event_rx.recv().await,
        Some(ServerEvent::Error { id: 1, .. })
    ));
    assert!(beta_worker_rx.try_recv().is_err());

    // Label only: delivered to the other swarm's coordinator.
    send!(2, None, Some("backend".to_string()));
    assert!(matches!(
        client_event_rx.recv().await,
        Some(ServerEvent::Done { id: 2 })
    ));
    match beta_coord_rx.try_recv() {
        Ok(ServerEvent::Notification {
            message,
            notification_type: NotificationType::Message { scope, .. },
            ..
        }) => {
            assert_eq!(scope.as_deref(), Some("dm"));
            assert!(message.starts_with("Cross-swarm DM from alpha (swarm 'swarm-a')"));
        }
        other => panic!("expected cross-swarm DM, got {other:?}"),
    }
    assert!(beta_worker_rx.try_recv().is_err());

    // Label + friendly name: delivered to that agent.
    send!(
        3,
        Some("beta-worker".to_string()),
        Some("swarm-b".to_string())
    );
    assert!(matches!(
        client_event_rx.recv().await,
        Some(ServerEvent::Done { id: 3 })
    ));
    assert!(matches!(
        beta_worker_rx.try_recv(),
        Ok(ServerEvent::Notification { .. })
    ));

    // Unknown swarm label is rejected.
    send!(4, None, Some("nope".to_string()));
    assert!(matches!(
        client_event_rx.recv().await,
        Some(ServerEvent::Error { id: 4, .. })
    ));

    crate::server::swarm_labels::reset_swarm_labels_for_test();
}

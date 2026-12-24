// Purpose: Check the starting marker, stream fanout to late viewers and turn publication lifetime.
// Invariants: Keep the runtime reserved until queued terminal events drain, including after task abortion.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_lifecycle_part_02_tests.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/client_event_control.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_part_01_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests/reload_starting.rs
// ├── crates/jcode-app-core/src/server/client_processing.rs
// ├── crates/jcode-app-core/src/server/reload_state.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: std [test]
// └── external: tokio [test]

#[test]
fn server_reload_starting_is_true_only_for_recent_starting_marker() {
    let _guard = crate::storage::lock_test_env();
    let _runtime = IsolatedRuntimeDir::new();

    assert!(!server_reload_starting());

    crate::server::write_reload_state(
        "reload-lifecycle-test",
        "test-hash",
        crate::server::ReloadPhase::Starting,
        Some("session_test_reload".to_string()),
    );
    assert!(server_reload_starting());

    crate::server::write_reload_state(
        "reload-lifecycle-test",
        "test-hash",
        crate::server::ReloadPhase::SocketReady,
        Some("session_test_reload".to_string()),
    );
    assert!(!server_reload_starting());
}

#[path = "client_lifecycle_tests/reload_starting.rs"]
mod reload_starting;

#[tokio::test]
async fn client_initiated_turn_fans_out_stream_and_terminal_events_to_live_attachments() {
    let _guard = crate::storage::lock_test_env();
    let _runtime = IsolatedRuntimeDir::new();
    let session_id = "session_live_attachment_fanout";

    let provider: Arc<dyn Provider> = Arc::new(FanoutStreamProvider);
    let registry = Registry::new(Arc::clone(&provider)).await;
    let mut session = crate::session::Session::create_with_id(session_id.to_string(), None, None);
    session.model = Some("fanout-stream".to_string());
    let agent = Arc::new(Mutex::new(Agent::new_with_session(
        provider, registry, session, None,
    )));

    let (origin_tx, mut origin_rx) = mpsc::unbounded_channel::<ServerEvent>();
    let (attached_tx, mut attached_rx) = mpsc::unbounded_channel::<ServerEvent>();
    let swarm_members = Arc::new(RwLock::new(HashMap::from([(
        session_id.to_string(),
        SwarmMember {
            session_id: session_id.to_string(),
            event_tx: origin_tx.clone(),
            event_txs: HashMap::from([("origin".to_string(), origin_tx.clone())]),
            working_dir: None,
            swarm_id: None,
            swarm_enabled: false,
            status: "ready".to_string(),
            detail: None,
            task_label: None,
            friendly_name: None,
            report_back_to_session_id: None,
            latest_completion_report: None,
            role: "agent".to_string(),
            joined_at: Instant::now(),
            last_status_change: Instant::now(),
            is_headless: false,
            output_tail: None,
            todo_progress: None,
            todo_items: Vec::new(),
            runtime: crate::protocol::SwarmMemberRuntime::default(),
        },
    )])));
    let swarms_by_id = Arc::new(RwLock::new(HashMap::new()));
    let event_history = Arc::new(RwLock::new(std::collections::VecDeque::new()));
    let event_counter = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let (swarm_event_tx, _) = broadcast::channel(8);
    let (processing_done_tx, mut processing_done_rx) = mpsc::unbounded_channel();
    let mut client_is_processing = false;
    let mut processing_message_id = None;
    let mut processing_session_id = None;
    let mut processing_task = None;

    start_processing_message(
        &SessionAgents::default(),
        None,
        ProcessingMessage {
            inline_html: false,
            jarvis_voice: false,
            id: 479,
            content: "stream to every attachment".to_string(),
            images: Vec::new(),
            system_reminder: None,
            active_skill: None,
            server_failover: false,
            typed: None,
        },
        session_id,
        &mut ProcessingState {
            client_is_processing: &mut client_is_processing,
            message_id: &mut processing_message_id,
            session_id: &mut processing_session_id,
            task: &mut processing_task,
        },
        &agent,
        &origin_tx,
        &processing_done_tx,
        Vec::new(),
        &SwarmStatusRefs {
            members: &swarm_members,
            swarms_by_id: &swarms_by_id,
            event_history: &event_history,
            event_counter: &event_counter,
            event_tx: &swarm_event_tx,
        },
    )
    .await;

    loop {
        let event = tokio::time::timeout(Duration::from_secs(2), recv_turn_payload(&mut origin_rx))
            .await
            .expect("origin should receive the initial stream event promptly")
            .expect("origin event channel should remain open");
        if matches!(event, ServerEvent::TextDelta { ref text } if text == "before attach") {
            break;
        }
    }

    crate::server::register_session_event_sender(
        &swarm_members,
        session_id,
        "attached",
        attached_tx,
    )
    .await;

    for rx in [&mut origin_rx, &mut attached_rx] {
        let mut saw_post_attach_delta = false;
        let mut saw_message_end = false;
        let mut saw_done = false;
        while !saw_post_attach_delta || !saw_message_end || !saw_done {
            let event = tokio::time::timeout(Duration::from_secs(2), recv_turn_payload(rx))
                .await
                .expect("attachment should receive streamed event promptly")
                .expect("attachment event channel should remain open");
            saw_post_attach_delta |= matches!(
                event,
                ServerEvent::TextDelta { ref text } if text == "after attach"
            );
            if matches!(event, ServerEvent::MessageEnd { .. }) {
                assert!(!saw_done, "MessageEnd must precede the terminal Done event");
                saw_message_end = true;
            }
            saw_done |= matches!(event, ServerEvent::Done { id: 479 });
        }
    }

    let (done_id, result, _, _, _, _) =
        tokio::time::timeout(Duration::from_secs(2), processing_done_rx.recv())
            .await
            .expect("processing should complete promptly")
            .expect("processing completion channel should remain open");
    assert_eq!(done_id, 479);
    result.expect("turn should complete successfully");

    if let Some(handle) = processing_task.take() {
        handle.await.expect("processing task join");
    }
}

#[tokio::test]
async fn turn_publication_reserves_runtime_until_aborted_or_finished_queue_drains() {
    let _guard = crate::storage::lock_test_env();
    let _env = IsolatedReloadRecoveryEnv::new();
    let provider: Arc<dyn Provider> = Arc::new(CompleteImmediatelyProvider);
    let registry = Registry::new(Arc::clone(&provider)).await;
    let mut agent = Agent::new(provider, registry);
    let initial_messages = agent.message_count();
    let reserved = agent.claim_server_turn().unwrap();
    let (output, _) = mpsc::unbounded_channel();
    assert!(agent.run_once("forbidden direct turn").await.is_err());
    assert!(agent.run_once_capture("forbidden capture").await.is_err());
    assert!(
        agent
            .run_once_streaming_mpsc("forbidden stream", Vec::new(), None, output)
            .await
            .is_err()
    );
    assert_eq!(
        agent.message_count(),
        initial_messages,
        "rejected entries must not touch transcript"
    );
    drop(reserved);
    for abort in [false, true] {
        let members = Arc::new(RwLock::new(HashMap::new()));
        // Block delivery so the forbidden handoff is deterministic.
        let blocked_delivery = members.write().await;
        let (tx, mut rx) = mpsc::unbounded_channel();
        let lease = agent.claim_server_turn().unwrap();
        let events = super::super::state::TurnEventChannel::new(
            agent.session_id().into(),
            Arc::clone(&members),
            tx,
            &lease,
        );
        let retained_sender = events.sender();
        let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
        let producer = tokio::spawn(async move {
            events
                .sender()
                .send(ServerEvent::TextDelta {
                    text: "old output".into(),
                })
                .unwrap();
            events.sender().send(ServerEvent::Done { id: 7 }).unwrap();
            ready_tx.send(()).unwrap();
            if abort {
                std::future::pending::<()>().await;
            }
            events.finish().await;
            drop(lease);
        });
        ready_rx.await.unwrap();
        if abort {
            producer.abort();
            assert!(producer.await.unwrap_err().is_cancelled());
        } else {
            // Drop the handle, not the task. Normal finalization must also
            // remain reserved while the publication queue is blocked.
            drop(producer);
        }
        assert!(
            agent.claim_server_turn().is_err(),
            "queue still owns the old turn"
        );
        assert!(rx.try_recv().is_err());
        drop(blocked_delivery);
        assert!(matches!(
            rx.recv().await,
            Some(ServerEvent::TurnStarted { .. })
        ));
        assert!(
            matches!(rx.recv().await, Some(ServerEvent::TurnEvent { event, .. })
            if matches!(&*event, ServerEvent::TextDelta { text } if text == "old output"))
        );
        assert!(
            matches!(rx.recv().await, Some(ServerEvent::TurnEvent { event, .. })
            if matches!(*event, ServerEvent::Done { id: 7 }))
        );
        let next = tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                if let Ok(lease) = agent.claim_server_turn() {
                    break lease;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("drained queue releases the runtime");
        assert!(
            retained_sender.send(ServerEvent::Done { id: 7 }).is_err(),
            "late producer clones cannot inject terminals into the new turn"
        );
        assert!(rx.try_recv().is_err());
        drop(next);
    }
}

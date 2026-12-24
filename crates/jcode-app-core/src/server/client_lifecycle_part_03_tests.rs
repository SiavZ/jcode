// Purpose: Race an immediate second message against completion of the previous turn.
// Invariants: Wait for terminal enqueue on success and error before accepting replacement work.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_lifecycle_part_03_tests.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_part_01_tests.rs
// ├── crates/jcode-app-core/src/server/client_processing.rs
// ├── crates/jcode-app-core/src/server/debug/clients.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: anyhow [test]
// ├── external: futures [test]
// ├── external: std [test]
// └── external: tokio [test]

#[tokio::test]
async fn terminal_done_then_immediate_message_reconciles_finished_turn() {
    let _guard = crate::storage::lock_test_env();
    let _env = IsolatedReloadRecoveryEnv::new();
    let session_id = "session_terminal_then_message";
    let provider: Arc<dyn Provider> = Arc::new(CompleteImmediatelyProvider);
    let registry = Registry::new(Arc::clone(&provider)).await;
    let mut session = crate::session::Session::create_with_id(session_id.into(), None, None);
    session.model = Some("complete-immediately".into());
    let agent = Arc::new(Mutex::new(Agent::new_with_session(
        provider, registry, session, None,
    )));
    let (event_tx, mut event_rx) = mpsc::unbounded_channel();
    let (done_tx, mut done_rx) = mpsc::unbounded_channel();
    let (request_tx, mut request_rx) = mpsc::unbounded_channel();
    let connections = Arc::new(RwLock::new(HashMap::new()));
    let members = Arc::new(RwLock::new(HashMap::new()));
    let swarms = Arc::new(RwLock::new(HashMap::new()));
    let history = Arc::new(RwLock::new(std::collections::VecDeque::new()));
    let counter = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let (swarm_tx, _) = broadcast::channel(8);
    let swarm = SwarmStatusRefs {
        members: &members,
        swarms_by_id: &swarms,
        event_history: &history,
        event_counter: &counter,
        event_tx: &swarm_tx,
    };
    let mut processing = false;
    let mut message_id = None;
    let mut processing_session = None;
    let mut task = None;
    let mut state = ProcessingState {
        client_is_processing: &mut processing,
        message_id: &mut message_id,
        session_id: &mut processing_session,
        task: &mut task,
    };

    // Another connection has accepted a turn but has not spawned its provider
    // task yet. Connection-local flags are idle and the Agent mutex is free.
    // Only the runtime reservation can reject this competing acceptance.
    let sessions = SessionAgents::default();
    sessions
        .register_new(session_id.into(), agent.clone())
        .await
        .unwrap();
    let initial_messages = agent.lock().await.message_count();
    let other_connection = agent.lock().await.claim_server_turn().unwrap();
    start_processing_message(
        &sessions,
        None,
        ProcessingMessage {
            inline_html: false,
            jarvis_voice: false,
            id: 1,
            content: "must not enter transcript".into(),
            images: Vec::new(),
            system_reminder: None,
            active_skill: None,
            server_failover: false,
            typed: None,
        },
        session_id,
        &mut state,
        &agent,
        &event_tx,
        &done_tx,
        Vec::new(),
        &swarm,
    )
    .await;
    assert!(matches!(event_rx.recv().await.unwrap(),
        ServerEvent::Error { id: 1, message, .. } if message == "Already processing a message"));
    assert!(!*state.client_is_processing);
    assert!(state.task.is_none());
    assert!(done_rx.try_recv().is_err());
    assert_eq!(agent.lock().await.message_count(), initial_messages);
    drop(other_connection);

    for (id, content) in [(1, "first turn"), (2, "acceptance back on laptop")] {
        request_tx
            .send(ProcessingMessage {
                inline_html: false,
                jarvis_voice: false,
                id,
                content: content.into(),
                images: Vec::new(),
                system_reminder: None,
                active_skill: None,
                server_failover: false,
                typed: None,
            })
            .unwrap();
        // Force the real actor's worst-case ordering: after Done, both input
        // and completion are ready, but biased select chooses input first.
        let message = tokio::select! {
            biased;
            message = request_rx.recv() => message.unwrap(),
            _ = done_rx.recv() => panic!("input must win the biased select"),
        };
        if id == 2 {
            assert!(
                *state.client_is_processing,
                "old local state is still busy after Done"
            );
            assert_eq!(*state.message_id, Some(1));
        }
        reconcile_processing_completions(
            None,
            &mut done_rx,
            &mut state,
            "connection",
            &connections,
            &swarm,
        )
        .await;
        assert!(!*state.client_is_processing);
        assert!(state.message_id.is_none());
        assert!(state.session_id.is_none());
        assert!(state.task.is_none());
        start_processing_message(
            &sessions,
            None,
            message,
            session_id,
            &mut state,
            &agent,
            &event_tx,
            &done_tx,
            Vec::new(),
            &swarm,
        )
        .await;
        assert!(*state.client_is_processing);
        assert_eq!(*state.message_id, Some(id));

        if id == 2 {
            // Delayed duplicates, including errors, must not clear the new
            // turn's handle or session and must not emit duplicate terminals.
            let stale_owner = tokio::spawn(async {}).id();
            done_tx
                .send((2, Ok(()), None, stale_owner, None, false))
                .unwrap();
            done_tx
                .send((
                    2,
                    Err(anyhow::anyhow!("late error")),
                    None,
                    stale_owner,
                    None,
                    false,
                ))
                .unwrap();
            reconcile_processing_completions(
                None,
                &mut done_rx,
                &mut state,
                "connection",
                &connections,
                &swarm,
            )
            .await;
            assert!(*state.client_is_processing);
            assert_eq!(*state.message_id, Some(2));
            assert_eq!(state.session_id.as_deref(), Some(session_id));
            assert!(state.task.is_some());
        }
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                match recv_turn_payload(&mut event_rx).await.unwrap() {
                    ServerEvent::Done { id: done_id } => {
                        assert_eq!(done_id, id, "no duplicate terminal from the previous turn");
                        break;
                    }
                    ServerEvent::Error { message, .. } => {
                        panic!("new turn was rejected: {message}")
                    }
                    _ => {}
                }
            }
        })
        .await
        .expect("each prompt must reach the provider and complete");
        // Deliberately do not poll completion here. The next Message must
        // reconcile it, rather than becoming a lost interleave.
    }
    reconcile_processing_completions(
        None,
        &mut done_rx,
        &mut state,
        "connection",
        &connections,
        &swarm,
    )
    .await;
    assert!(!*state.client_is_processing);
    assert!(
        sessions
            .last_turn_failure(session_id, &*agent.lock().await)
            .is_none()
    );
    let persisted = crate::session::Session::load(session_id).unwrap();
    for expected in ["first turn", "acceptance back on laptop"] {
        assert!(
            persisted.messages.iter().any(|message| {
                message.content.iter().any(
                    |block| matches!(block, ContentBlock::Text { text, .. } if text == expected),
                )
            }),
            "prompt must be persisted as a real model turn: {expected}"
        );
    }
}

#[tokio::test]
async fn terminal_reconciliation_waits_for_terminal_enqueue_for_done_and_error() {
    let _guard = crate::storage::lock_test_env();
    let _env = IsolatedReloadRecoveryEnv::new();
    for failed in [false, true] {
        let (done_tx, mut done_rx) = mpsc::unbounded_channel();
        let (event_tx, mut event_rx) = mpsc::unbounded_channel();
        let (release_tx, release_rx) = tokio::sync::oneshot::channel();
        let mut task = Some(tokio::spawn(async move {
            let result = if failed {
                Err(anyhow::anyhow!("terminal test error"))
            } else {
                Ok(())
            };
            done_tx
                .send((7, result, None, tokio::task::id(), None, false))
                .unwrap();
            // Deterministically simulate preemption between the two sends.
            release_rx.await.unwrap();
            let terminal = if failed {
                ServerEvent::Error {
                    server_resumes: false,
                    id: 7,
                    message: "terminal test error".into(),
                    retry_after_secs: Some(3),
                }
            } else {
                ServerEvent::Done { id: 7 }
            };
            event_tx.send(terminal).unwrap();
        }));
        let completion = done_rx.recv().await.unwrap();
        let mut processing = true;
        let mut message_id = Some(7);
        let mut session_id = Some("session_terminal_enqueue_gap".to_string());
        let mut state = ProcessingState {
            client_is_processing: &mut processing,
            message_id: &mut message_id,
            session_id: &mut session_id,
            task: &mut task,
        };
        let (disconnect_tx, _) = mpsc::unbounded_channel();
        let connections = Arc::new(RwLock::new(HashMap::from([(
            "connection".into(),
            ClientConnectionInfo {
                supports_user_response: false,
                ask_user_tx: None,
                client_id: "connection".into(),
                session_id: "session_terminal_enqueue_gap".into(),
                client_instance_id: None,
                debug_client_id: None,
                connected_at: Instant::now(),
                last_seen: Instant::now(),
                is_processing: true,
                current_tool_name: Some("old tool".into()),
                terminal_env: Vec::new(),
                disconnect_tx,
            },
        )])));
        let members = Arc::new(RwLock::new(HashMap::new()));
        let swarms = Arc::new(RwLock::new(HashMap::new()));
        let history = Arc::new(RwLock::new(std::collections::VecDeque::new()));
        let counter = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let (swarm_tx, _) = broadcast::channel(8);
        let swarm = SwarmStatusRefs {
            members: &members,
            swarms_by_id: &swarms,
            event_history: &history,
            event_counter: &counter,
            event_tx: &swarm_tx,
        };
        {
            let reconcile = reconcile_processing_completions(
                Some(completion),
                &mut done_rx,
                &mut state,
                "connection",
                &connections,
                &swarm,
            );
            tokio::pin!(reconcile);
            assert!(
                futures::poll!(&mut reconcile).is_pending(),
                "must not retire before terminal enqueue"
            );
            assert!(event_rx.try_recv().is_err());
            release_tx.send(()).unwrap();
            reconcile.await;
        }
        assert!(!*state.client_is_processing);
        assert!(state.message_id.is_none());
        assert!(state.session_id.is_none());
        assert!(state.task.is_none());
        let connections = connections.read().await;
        assert!(!connections["connection"].is_processing);
        assert!(connections["connection"].current_tool_name.is_none());
        let terminal = event_rx
            .try_recv()
            .expect("terminal is queued before new turn can start");
        if failed {
            assert!(matches!(
                terminal,
                ServerEvent::Error {
                    id: 7,
                    retry_after_secs: Some(3),
                    ..
                }
            ));
        } else {
            assert!(matches!(terminal, ServerEvent::Done { id: 7 }));
        }
        assert!(event_rx.try_recv().is_err(), "one terminal event only");
    }
}

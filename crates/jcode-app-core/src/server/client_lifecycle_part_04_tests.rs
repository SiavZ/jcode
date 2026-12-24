// Purpose: Exercise persisted recovery delivery and simultaneous session admission during server reload.
// Invariants: Mark intents delivered only after acceptance and reject new turns for every session while starting.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_lifecycle_part_04_tests.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_part_01_tests.rs
// ├── crates/jcode-app-core/src/server/client_processing.rs
// ├── crates/jcode-app-core/src/server/reload_recovery.rs
// ├── crates/jcode-app-core/src/server/reload_state.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/tool/selfdev/mod.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: anyhow [test]
// ├── external: chrono [test]
// ├── external: std [test]
// └── external: tokio [test]

#[test]
fn accepted_reload_recovery_continuation_marks_intent_delivered() -> anyhow::Result<()> {
    let _lock = crate::storage::lock_test_env();
    let _env = IsolatedReloadRecoveryEnv::new();
    // Another serverless window starts draining just as this server resumes.
    crate::server::ReloadState {
        request_id: "other-window".into(),
        hash: "other-build".into(),
        phase: crate::server::ReloadPhase::Starting,
        pid: std::process::id() + 1,
        timestamp: chrono::Utc::now().to_rfc3339(),
        detail: None,
    }
    .write();
    let session_id = "session_accepted_reload_recovery";
    let continuation = "stored continuation accepted by server";

    super::super::reload_recovery::persist_intent(
        "reload-accepted-continuation",
        session_id,
        super::super::reload_recovery::ReloadRecoveryRole::InterruptedPeer,
        crate::tool::selfdev::ReloadRecoveryDirective {
            reconnect_notice: Some("stored notice".to_string()),
            continuation_message: continuation.to_string(),
            ..Default::default()
        },
        "synthetic accepted continuation test",
    )?;
    assert!(super::super::reload_recovery::has_pending_for_session(
        session_id
    ));

    let rt = tokio::runtime::Runtime::new().expect("runtime");
    rt.block_on(async {
        let provider: Arc<dyn Provider> = Arc::new(CompleteImmediatelyProvider);
        let registry = Registry::new(Arc::clone(&provider)).await;
        let mut session =
            crate::session::Session::create_with_id(session_id.to_string(), None, None);
        session.model = Some("complete-immediately".to_string());
        let agent = Arc::new(Mutex::new(Agent::new_with_session(
            provider, registry, session, None,
        )));

        let (client_event_tx, mut client_event_rx) = mpsc::unbounded_channel::<ServerEvent>();
        let (processing_done_tx, mut processing_done_rx) = mpsc::unbounded_channel();
        let mut client_is_processing = false;
        let mut processing_message_id = None;
        let mut processing_session_id = None;
        let mut processing_task = None;
        let swarm_members = Arc::new(RwLock::new(HashMap::new()));
        let swarms_by_id = Arc::new(RwLock::new(HashMap::new()));
        let event_history = Arc::new(RwLock::new(std::collections::VecDeque::new()));
        let event_counter = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let (swarm_event_tx, _) = broadcast::channel(8);

        start_processing_message(
            &SessionAgents::default(),
            None,
            ProcessingMessage {
                inline_html: false,
                jarvis_voice: false,
                id: 77,
                content: "continue after reload".to_string(),
                images: Vec::new(),
                system_reminder: Some(continuation.to_string()),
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
            &client_event_tx,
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

        assert!(client_is_processing);
        assert_eq!(processing_message_id, Some(77));
        assert_eq!(processing_session_id.as_deref(), Some(session_id));
        assert!(processing_task.is_some());
        let (done_id, result, _report, _, _, _) =
            tokio::time::timeout(std::time::Duration::from_secs(5), processing_done_rx.recv())
                .await
                .expect("processing task should finish")
                .expect("processing task should report completion");
        assert_eq!(done_id, 77);
        result?;
        assert!(
            !super::super::reload_recovery::has_pending_for_session(session_id),
            "the exact hidden continuation should consume the durable intent"
        );
        if let Some(handle) = processing_task.take() {
            handle.await.expect("processing task join");
        }
        client_is_processing = false;
        processing_message_id = None;
        processing_session_id = None;
        while client_event_rx.try_recv().is_ok() {}
        let message_count = agent.lock().await.message_count();
        let event_count = event_counter.load(std::sync::atomic::Ordering::Relaxed);

        // A stale History continuation arriving after the final answer is a
        // no-op even if it carries an invalid skill. No turn/skill/status edits.
        // The replay is reminder-only: a delivered reminder that arrives with
        // real content is stripped and the content runs as a new prompt (see
        // delivered_replay_is_reminder_only), so it is not a no-op.
        start_processing_message(
            &SessionAgents::default(),
            None,
            ProcessingMessage {
                inline_html: false,
                jarvis_voice: false,
                id: 78,
                content: String::new(),
                images: Vec::new(),
                system_reminder: Some(continuation.to_string()),
                active_skill: Some("nonexistent-replay-skill".to_string()),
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
            &client_event_tx,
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
        assert!(!client_is_processing);
        assert!(processing_message_id.is_none());
        assert!(processing_session_id.is_none());
        assert!(processing_task.is_none());
        assert_eq!(agent.lock().await.message_count(), message_count);
        assert_eq!(
            event_counter.load(std::sync::atomic::Ordering::Relaxed),
            event_count
        );
        assert!(processing_done_rx.try_recv().is_err());
        assert!(matches!(
            client_event_rx.try_recv(),
            Ok(ServerEvent::Done { id: 78 })
        ));
        assert!(client_event_rx.try_recv().is_err());

        // Unrelated reminders and ordinary prompts (even the exact body) are
        // not replays. A fresh intent in this session is accepted as well.
        for (id, reminder) in [
            (79, Some("ordinary reminder")),
            (80, None),
            (81, Some(continuation)),
        ] {
            if id == 81 {
                super::super::reload_recovery::persist_intent(
                    "reload-next",
                    session_id,
                    super::super::reload_recovery::ReloadRecoveryRole::InterruptedPeer,
                    crate::tool::selfdev::ReloadRecoveryDirective {
                        reconnect_notice: None,
                        continuation_message: continuation.to_string(),
                        ..Default::default()
                    },
                    "next reload",
                )?;
            }
            start_processing_message(
                &SessionAgents::default(),
                None,
                ProcessingMessage {
                    inline_html: false,
                    jarvis_voice: false,
                    id,
                    content: continuation.to_string(),
                    images: Vec::new(),
                    system_reminder: reminder.map(str::to_string),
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
                &client_event_tx,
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
            assert!(client_is_processing);
            assert_eq!(processing_message_id, Some(id));
            let (done_id, result, _, _, _, _) =
                tokio::time::timeout(std::time::Duration::from_secs(5), processing_done_rx.recv())
                    .await?
                    .expect("accepted turn completion");
            assert_eq!(done_id, id);
            result?;
            processing_task.take().unwrap().await?;
            client_is_processing = false;
            processing_message_id = None;
            processing_session_id = None;
        }
        Ok::<(), anyhow::Error>(())
    })?;

    Ok(())
}

#[test]
fn reload_starting_rejects_new_turns_for_multiple_sessions() {
    let _guard = crate::storage::lock_test_env();
    let _runtime = IsolatedRuntimeDir::new();
    crate::server::write_reload_state(
        "reload-lifecycle-multi-starting",
        "test-hash",
        crate::server::ReloadPhase::Starting,
        Some("session_alpha".to_string()),
    );

    let rt = tokio::runtime::Runtime::new().expect("runtime");
    rt.block_on(async {
        let forked = Arc::new(AtomicBool::new(false));
        let provider: Arc<dyn Provider> = Arc::new(PanicOnForkProvider {
            forked: Arc::clone(&forked),
        });
        let registry = Registry::new(Arc::clone(&provider)).await;
        let swarm_members = Arc::new(RwLock::new(HashMap::new()));
        let swarms_by_id = Arc::new(RwLock::new(HashMap::new()));
        let event_history = Arc::new(RwLock::new(std::collections::VecDeque::new()));
        let event_counter = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let (swarm_event_tx, _) = broadcast::channel(8);

        for (message_id, session_id) in [
            (101, "session_alpha"),
            (102, "session_beta"),
            (103, "session_gamma"),
        ] {
            let mut session =
                crate::session::Session::create_with_id(session_id.to_string(), None, None);
            session.model = Some("panic-on-fork".to_string());
            let agent = Arc::new(Mutex::new(Agent::new_with_session(
                Arc::clone(&provider),
                registry.clone(),
                session,
                None,
            )));

            let (client_event_tx, mut client_event_rx) = mpsc::unbounded_channel::<ServerEvent>();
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
                    id: message_id,
                    content: format!("do not start {session_id} during reload"),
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
                &client_event_tx,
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

            let event = tokio::time::timeout(
                std::time::Duration::from_millis(250),
                client_event_rx.recv(),
            )
            .await
            .expect("reload guard should emit promptly for every session")
            .expect("reload event should be sent to client");
            assert!(
                matches!(event, ServerEvent::Reloading { new_socket: None }),
                "expected Reloading event for {session_id}, got {event:?}"
            );
            assert!(
                client_event_rx.try_recv().is_err(),
                "reload guard should only emit one reload notification for {session_id}"
            );
            assert!(
                !client_is_processing,
                "{session_id} should not enter processing during reload"
            );
            assert_eq!(processing_message_id, None);
            assert_eq!(processing_session_id, None);
            assert!(
                processing_task.is_none(),
                "{session_id} should not spawn a processing task during reload"
            );
            assert!(processing_done_rx.try_recv().is_err());
        }

        assert!(
            !forked.load(Ordering::SeqCst),
            "rejecting multiple sessions during reload should not fork or invoke provider work"
        );
    });
}

// Purpose: Exercise worker reports and background completions for idle, busy, cancelled and externally controlled sessions.
// Invariants: Queue a busy recipient without reviving a cancelled root or running a model turn in external mode.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/background_wake_tests.rs
// ├── crates/jcode-app-core/src/server/background_tasks.rs
// ├── crates/jcode-app-core/src/server/background_wake.rs
// ├── crates/jcode-app-core/src/server/live_turn.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/tests.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn swarm_worker_report_wakes_idle_root_and_queues_for_busy_root() {
    let _env_lock = crate::storage::lock_test_env();
    for busy in [false, true] {
        let provider = Arc::new(StreamingMockProvider::default());
        provider.queue_response(vec![
            StreamEvent::TextDelta("Assigning the next chunk.".into()),
            StreamEvent::MessageEnd { stop_reason: None },
        ]);
        let agent = test_agent(provider).await;
        let session_id = agent.lock().await.session_id().to_string();
        let sessions = Arc::new(crate::server::session_manager::SessionManager::from_agents(
            HashMap::from([(session_id.clone(), agent.clone())]),
        ));
        let queues: SessionInterruptQueues = Arc::new(RwLock::new(HashMap::new()));
        let (tx, mut rx) = mpsc::unbounded_channel();
        let members = Arc::new(RwLock::new(HashMap::from([(
            session_id.clone(),
            attached_swarm_member(&session_id, tx),
        )])));
        let (swarms, history, counter, events) = empty_swarm_status_state();
        let report = crate::bus::SwarmWorkerReported {
            session_id: session_id.clone(),
            worker_session_id: "finished-worker".into(),
            notification: "Worker finished parser tests and is ready for more.".into(),
        };
        let reservation = if busy { Some(agent.lock().await) } else { None };
        let queue = if let Some(guard) = reservation.as_ref() {
            let queue = guard.soft_interrupt_queue();
            queues
                .write()
                .await
                .insert(session_id.clone(), queue.clone());
            Some(queue)
        } else {
            None
        };
        crate::server::background_tasks::dispatch_swarm_worker_report(
            &report,
            &sessions,
            &queues,
            crate::server::live_turn::LiveTurnSwarmContext::new(
                &members, &swarms, &history, &counter, &events,
            ),
        )
        .await;
        if let Some(queue) = queue {
            assert_eq!(
                queue.lock().unwrap().len(),
                1,
                "busy root must receive the report without a new turn"
            );
        } else {
            timeout(Duration::from_secs(120), async {
                loop {
                    if matches!(
                        rx.recv().await.map(unwrap_test_turn_event),
                        Some(ServerEvent::Done { .. })
                    ) {
                        break;
                    }
                }
            })
            .await
            .expect("idle root should wake and finish a real tracked turn");
            let guard = agent.lock().await;
            assert!(guard.messages().iter().any(|message| {
                message.content.iter().any(|block| matches!(block,
                    crate::message::ContentBlock::Text { text, .. } if text.contains(&report.notification)))
            }), "worker report must reach model context, not just UI");
        }
    }
}

#[tokio::test]
async fn swarm_worker_report_does_not_revive_cancelled_root() {
    let _env_lock = crate::storage::lock_test_env();
    let provider = Arc::new(StreamingMockProvider::default());
    let agent = test_agent(provider).await;
    let session_id = agent.lock().await.session_id().to_string();
    let sessions = Arc::new(crate::server::session_manager::SessionManager::from_agents(
        HashMap::from([(session_id.clone(), agent.clone())]),
    ));
    let queues: SessionInterruptQueues = Arc::new(RwLock::new(HashMap::new()));
    let (tx, mut rx) = mpsc::unbounded_channel();
    let mut member = attached_swarm_member(&session_id, tx);
    member.status = "stopped".into();
    let members = Arc::new(RwLock::new(HashMap::from([(session_id.clone(), member)])));
    let (swarms, history, counter, events) = empty_swarm_status_state();
    crate::server::background_tasks::dispatch_swarm_worker_report(
        &crate::bus::SwarmWorkerReported {
            session_id: session_id.clone(),
            worker_session_id: "worker".into(),
            notification: "done".into(),
        },
        &sessions,
        &queues,
        crate::server::live_turn::LiveTurnSwarmContext::new(
            &members, &swarms, &history, &counter, &events,
        ),
    )
    .await;
    assert!(rx.try_recv().is_err());
    assert!(
        agent
            .lock()
            .await
            .soft_interrupt_queue()
            .lock()
            .unwrap()
            .is_empty()
    );
    assert_eq!(members.read().await[&session_id].status, "stopped");
}

#[tokio::test]
async fn background_task_wake_runs_live_session_immediately_when_idle() {
    // Serialize with tests that set JCODE_WAKE_MODE=external process-wide.
    let _env_lock = crate::storage::lock_test_env();
    let provider = Arc::new(StreamingMockProvider::default());
    provider.queue_response(vec![
        StreamEvent::TextDelta("Build result processed.".to_string()),
        StreamEvent::MessageEnd { stop_reason: None },
    ]);
    let provider_dyn: Arc<dyn Provider> = provider.clone();
    let agent = test_agent(provider_dyn).await;
    let session_id = agent.lock().await.session_id().to_string();
    let sessions = Arc::new(crate::server::session_manager::SessionManager::from_agents(
        HashMap::from([(session_id.clone(), agent.clone())]),
    ));
    let soft_interrupt_queues: SessionInterruptQueues = Arc::new(RwLock::new(HashMap::new()));
    let (member_event_tx, mut member_event_rx) = mpsc::unbounded_channel();
    let swarm_members = Arc::new(RwLock::new(HashMap::from([(
        session_id.clone(),
        attached_swarm_member(&session_id, member_event_tx),
    )])));
    let task = BackgroundTaskCompleted {
        task_id: "bgwake".to_string(),
        tool_name: "selfdev-build".to_string(),
        display_name: None,
        session_id: session_id.clone(),
        status: BackgroundTaskStatus::Completed,
        exit_code: Some(0),
        output_preview: "done\n".to_string(),
        output_file: std::env::temp_dir().join("bgwake.output"),
        duration_secs: 1.4,
        notify: true,
        wake: true,
    };

    let (swarms_by_id, event_history, event_counter, swarm_event_tx) = empty_swarm_status_state();
    dispatch_background_task_completion(
        &task,
        &sessions,
        &soft_interrupt_queues,
        &swarm_members,
        &swarms_by_id,
        &event_history,
        &event_counter,
        &swarm_event_tx,
    )
    .await;

    let notification = timeout(Duration::from_secs(120), async {
        loop {
            match member_event_rx.recv().await.map(unwrap_test_turn_event) {
                Some(ServerEvent::Notification {
                    notification_type,
                    message,
                    ..
                }) => return (notification_type, message),
                Some(_) => continue,
                None => panic!("member stream closed before notification"),
            }
        }
    })
    .await
    .expect("background task notification should arrive promptly");

    match notification.0 {
        NotificationType::Message { scope, channel, .. } => {
            assert_eq!(scope.as_deref(), Some("background_task"));
            assert!(channel.is_none());
        }
        other => panic!("unexpected notification type: {other:?}"),
    }
    assert!(notification.1.contains("**Background task** `bgwake`"));

    let streamed = timeout(Duration::from_secs(120), async {
        loop {
            match member_event_rx.recv().await.map(unwrap_test_turn_event) {
                Some(ServerEvent::TextDelta { text })
                    if text.contains("Build result processed.") =>
                {
                    return text;
                }
                Some(_) => continue,
                None => panic!("member stream closed before wake ran"),
            }
        }
    })
    .await
    .expect("wake delivery should start streaming promptly");
    assert!(streamed.contains("Build result processed."));

    let guard = agent.lock().await;
    assert!(guard.messages().iter().any(|message| {
        message.role == Role::User
            && message
                .content_preview()
                .contains("**Background task** `bgwake`")
    }));
}

#[tokio::test]
async fn external_background_task_wake_emits_request_without_starting_turn() {
    let _env_lock = crate::storage::lock_test_env();
    let _wake_mode = ScopedEnvVar::set("JCODE_WAKE_MODE", "external");
    let provider = Arc::new(StreamingMockProvider::default());
    provider.queue_response(vec![
        StreamEvent::TextDelta("must not run".to_string()),
        StreamEvent::MessageEnd { stop_reason: None },
    ]);
    let provider_dyn: Arc<dyn Provider> = provider;
    let agent = test_agent(provider_dyn).await;
    let session_id = agent.lock().await.session_id().to_string();
    let initial_message_count = agent.lock().await.messages().len();
    let sessions = Arc::new(crate::server::session_manager::SessionManager::from_agents(
        HashMap::from([(session_id.clone(), agent.clone())]),
    ));
    let soft_interrupt_queues: SessionInterruptQueues = Arc::new(RwLock::new(HashMap::new()));
    let (member_event_tx, mut member_event_rx) = mpsc::unbounded_channel();
    let swarm_members = Arc::new(RwLock::new(HashMap::from([(
        session_id.clone(),
        attached_swarm_member(&session_id, member_event_tx),
    )])));
    let task = BackgroundTaskCompleted {
        task_id: "external-wake".to_string(),
        tool_name: "bash".to_string(),
        display_name: None,
        session_id: session_id.clone(),
        status: BackgroundTaskStatus::Completed,
        exit_code: Some(0),
        output_preview: "done\n".to_string(),
        output_file: std::env::temp_dir().join("external-wake.output"),
        duration_secs: 0.1,
        notify: false,
        wake: true,
    };
    let (swarms_by_id, event_history, event_counter, swarm_event_tx) = empty_swarm_status_state();

    dispatch_background_task_completion(
        &task,
        &sessions,
        &soft_interrupt_queues,
        &swarm_members,
        &swarms_by_id,
        &event_history,
        &event_counter,
        &swarm_event_tx,
    )
    .await;

    let lifecycle = timeout(Duration::from_secs(120), member_event_rx.recv())
        .await
        .expect("silent lifecycle should arrive promptly")
        .expect("member event stream should remain open");
    assert!(matches!(lifecycle, ServerEvent::Notification {
        notification_type: crate::protocol::NotificationType::Message { scope: Some(scope), .. },
        ..
    } if scope == "background_activity"));

    let event = timeout(Duration::from_secs(120), member_event_rx.recv())
        .await
        .expect("external wake request should arrive promptly")
        .expect("member event stream should remain open");
    match event {
        ServerEvent::WakeRequested {
            session_id: event_session_id,
            reason,
            notification,
        } => {
            assert_eq!(event_session_id, session_id);
            assert_eq!(reason, "background_task_completed");
            assert!(notification.contains("**Background task** `external-wake`"));
        }
        other => panic!("unexpected external wake event: {other:?}"),
    }

    assert!(
        timeout(Duration::from_millis(100), member_event_rx.recv())
            .await
            .is_err(),
        "external mode must not stream an autonomous model turn"
    );
    assert_eq!(agent.lock().await.messages().len(), initial_message_count);
    assert!(soft_interrupt_queues.read().await.is_empty());
}

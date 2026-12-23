// Purpose: Exercise live-only admission, terminal failure retention and mobile execution snapshots on paired connections.
// Invariants: Reject disappeared live targets, retain failure status without replay and fail handoff if required persistence fails.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_lifecycle_tests/reattach.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_daemon_continuation_socket_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_part_01_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests.rs
// ├── crates/jcode-app-core/src/server/debug_server_state.rs
// ├── crates/jcode-app-core/src/server/file_touch_service.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/util.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn require_live_subscribe_rejects_saved_and_missing_targets_without_a_fallback() {
    let _lock = crate::storage::lock_test_env();
    let home = IsolatedReloadRecoveryEnv::new();
    let root = home._home.path();
    let mut saved = crate::session::Session::create(None, Some("disk only".into()));
    saved.working_dir = Some(root.display().to_string());
    saved.save().unwrap();
    assert!(crate::session::session_exists(&saved.id));
    let sessions = SessionAgents::default();
    let connect = daemon_connections(Default::default(), sessions.clone());
    for (target, cwd) in [
        (Some(saved.id.as_str()), None),
        (Some(saved.id.as_str()), Some(root)),
        (Some("session_missing"), Some(root)),
        (None, Some(root)),
    ] {
        let (task, mut reader, mut writer) = connect();
        send(
            &mut writer,
            json!({"type":"subscribe", "id":1, "require_live":true,
                "target_session_id":target, "working_dir":cwd}),
        )
        .await;
        // Rejection precedes even the Ack sent by a provisional connection.
        let event = receive(&mut reader).await;
        assert!(
            matches!(event, ServerEvent::Error { id: 1, ref message, .. }
            if message.starts_with("Unknown session")),
            "{event:?}"
        );
        drop((reader, writer));
        task.await.unwrap().unwrap();
        assert!(sessions.read().await.is_empty());
    }

    // Ordinary Subscribe still restores the same transcript. A live-only
    // subscriber on the same daemon must then share exactly that agent.
    let (owner, mut reader, mut writer) = connect();
    send(
        &mut writer,
        json!({"type":"subscribe", "id":2, "target_session_id":saved.id}),
    )
    .await;
    assert_eq!(receive_session_id(&mut reader).await, saved.id);
    let agent = sessions.read().await[&saved.id].clone();
    let (viewer, mut rx, mut tx) = connect();
    send(&mut tx, json!({"type":"ping", "id":3})).await;
    assert!(
        matches!(receive(&mut rx).await, ServerEvent::Pong { capabilities, .. }
        if capabilities.iter().any(|cap| cap == "live_attach"))
    );
    send(
        &mut tx,
        json!({"type":"subscribe", "id":4, "target_session_id":saved.id, "require_live":true}),
    )
    .await;
    assert_eq!(receive_session_id(&mut rx).await, saved.id);
    assert!(Arc::ptr_eq(&agent, &sessions.read().await[&saved.id]));
    drop((rx, tx));
    viewer.await.unwrap().unwrap();
    drop((reader, writer));
    owner.await.unwrap().unwrap();
}

#[tokio::test]
async fn require_live_subscribe_cannot_restore_after_the_target_disappears() {
    let _lock = crate::storage::lock_test_env();
    let home = IsolatedReloadRecoveryEnv::new();
    let mut saved = crate::session::Session::create(None, Some("live then gone".into()));
    saved.working_dir = Some(home._home.path().display().to_string());
    saved.save().unwrap();
    let id = saved.id.clone();
    let agent = Agent::new_with_session(
        Arc::new(ContinuationProvider::default()),
        Registry::empty(),
        saved,
        None,
    );
    let sessions = SessionAgents::default();
    sessions
        .register_new(id.clone(), Arc::new(Mutex::new(agent)))
        .await
        .unwrap();
    // Ack proves initial cwd resolution saw the live agent. Hold its resume
    // gate until the agent is gone, leaving a valid transcript on disk.
    let gate = sessions.reserve(&id).await;
    let (task, mut reader, mut writer) = daemon_connections(Default::default(), sessions.clone())();
    send(
        &mut writer,
        json!({"type":"subscribe", "id":1, "target_session_id":id,
            "require_live":true, "continue_on_disconnect":true}),
    )
    .await;
    assert!(matches!(
        receive(&mut reader).await,
        ServerEvent::Ack { id: 1 }
    ));
    assert!(sessions.remove(&id).await.is_some());
    assert!(crate::session::session_exists(&id));
    drop(gate);
    assert!(
        matches!(receive(&mut reader).await, ServerEvent::Error { id: 1, message, .. }
        if message == format!("Unknown session '{id}': not live on this server"))
    );
    drop((reader, writer));
    tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .expect("an unclaimed placeholder must not enter reconnect grace")
        .unwrap()
        .unwrap();
    assert!(sessions.read().await.is_empty());
}

#[tokio::test]
async fn last_turn_failure_survives_idle_eof_and_reattach_without_replay() {
    let _lock = crate::storage::lock_test_env();
    let home = IsolatedReloadRecoveryEnv::new();
    let _test = jcode_env::EnvVarGuard::set("JCODE_TEST_SESSION", "1");
    let _tmp = jcode_env::EnvVarGuard::set("TMPDIR", home._runtime.path());
    let provider = ContinuationProvider {
        failures: &["invalid_request (invalid_parameter): sensitive-provider-body"],
        ..Default::default()
    };
    let sessions = SessionAgents::default();
    let clients = Arc::new(RwLock::new(HashMap::new()));
    let members = Arc::new(RwLock::new(HashMap::new()));
    let connect = daemon_connections_with_state(
        provider.clone(),
        sessions.clone(),
        clients.clone(),
        members.clone(),
    );
    let (task, mut reader, mut writer) = connect();
    send(
        &mut writer,
        json!({"type":"subscribe", "id":1, "working_dir":home._home.path()}),
    )
    .await;
    let sid = receive_session_id(&mut reader).await;
    send(
        &mut writer,
        json!({"type":"message", "id":2, "content":"private-original-prompt"}),
    )
    .await;
    loop {
        match receive(&mut reader).await {
            ServerEvent::Error { id: 2, message, .. } => {
                assert!(message.contains("sensitive-provider-body"));
                break;
            }
            ServerEvent::Done { id: 2 } => panic!("expected a terminal failure"),
            _ => {}
        }
    }
    history_after_terminal(&mut reader, &mut writer).await;
    assert_eq!(members.read().await[&sid].status, "failed");
    drop((reader, writer));
    task.await.unwrap().unwrap();
    assert!(sessions.read().await.is_empty());
    assert!(members.read().await.is_empty());

    let (task, mut reader, mut writer) = connect();
    send(
        &mut writer,
        json!({"type":"subscribe", "id":4, "target_session_id":sid}),
    )
    .await;
    assert_eq!(receive_session_id(&mut reader).await, sid);
    while !matches!(receive(&mut reader).await, ServerEvent::Done { id: 4 }) {}
    let debug_session = || async {
        let output = crate::server::debug_server_state::maybe_handle_server_state_command(
            "sessions",
            &sessions,
            &clients,
            &members,
            &Default::default(),
            &crate::server::ServerIdentity {
                id: "fixture".into(),
                name: "fixture".into(),
                icon: "test".into(),
                git_hash: "test".into(),
                version: "test".into(),
            },
            Instant::now(),
            &Default::default(),
            &Default::default(),
            &Default::default(),
            &Default::default(),
            &FileTouchService::new(),
            &Default::default(),
            &Default::default(),
            &Default::default(),
            &Default::default(),
            &Default::default(),
            &Default::default(),
        )
        .await
        .unwrap()
        .unwrap();
        assert!(!output.contains("sensitive-provider-body"));
        assert!(!output.contains("private-original-prompt"));
        let rows: Vec<serde_json::Value> = serde_json::from_str(&output).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["session_id"], sid);
        rows.into_iter().next().unwrap()
    };
    let row = debug_session().await;
    assert_eq!(row["status"], "ready");
    assert_eq!(row["is_processing"], false);
    assert_eq!(row["last_turn_failure"]["category"], "stream_error");
    assert!(row["last_turn_failure"]["age_secs"].is_u64());
    assert_eq!(
        provider.calls.load(Ordering::SeqCst),
        1,
        "no implicit replay"
    );

    let owner = sessions.read().await[&sid].clone();
    let busy = owner.lock().await;
    let row = tokio::time::timeout(Duration::from_secs(1), debug_session())
        .await
        .unwrap();
    assert!(row.get("last_turn_failure").is_none(), "tail unavailable");
    drop(busy);
    drop(owner);
    send(
        &mut writer,
        json!({
            "type":"message", "id":5, "content":"rejected", "active_skill":"missing-test-skill"
        }),
    )
    .await;
    loop {
        match receive(&mut reader).await {
            ServerEvent::Error { id: 5, message, .. } => {
                assert!(message.contains("missing-test-skill"));
                break;
            }
            ServerEvent::Done { id: 5 } => panic!("skill should have been rejected"),
            _ => {}
        }
    }
    assert_eq!(
        debug_session().await["last_turn_failure"]["category"],
        "stream_error"
    );

    send(
        &mut writer,
        json!({"type":"message", "id":2, "content":"next prompt"}),
    )
    .await;
    while !matches!(receive(&mut reader).await, ServerEvent::Done { id: 2 }) {}
    history_after_terminal(&mut reader, &mut writer).await;
    assert_eq!(provider.calls.load(Ordering::SeqCst), 2);
    assert!(debug_session().await.get("last_turn_failure").is_none());
    drop((reader, writer));
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn only_mobile_execution_persists_blank_sessions_for_cold_attach() {
    let _lock = crate::storage::lock_test_env();
    let home = IsolatedReloadRecoveryEnv::new();
    let root = home._home.path();
    for mode in ["0", "1"] {
        let _mode = jcode_env::EnvVarGuard::set("JCODE_MOBILE_EXECUTION", mode);
        let (task, mut reader, mut writer) = connect_fresh();
        send(
            &mut writer,
            json!({"type":"subscribe", "id":1, "working_dir":root, "continue_on_disconnect":true}),
        )
        .await;
        let id = receive_session_id(&mut reader).await;
        assert_eq!(crate::session::session_exists(&id), mode == "1");
        drop((reader, writer));
        task.await.unwrap().unwrap();
        if mode == "0" {
            assert!(!crate::session::session_exists(&id));
            continue;
        }

        // A replacement container shares only storage, not live agents or cwd.
        let (task, mut reader, mut writer) = connect_fresh();
        send(
            &mut writer,
            json!({"type":"subscribe", "id":2, "target_session_id":id, "continue_on_disconnect":true}),
        )
        .await;
        assert_eq!(receive_session_id(&mut reader).await, id);
        send(&mut writer, json!({"type":"split", "id":3})).await;
        let child = loop {
            match receive(&mut reader).await {
                ServerEvent::SplitResponse { new_session_id, .. } => break new_session_id,
                ServerEvent::Error { message, .. } => panic!("split failed: {message}"),
                _ => {}
            }
        };
        send(&mut writer, json!({"type":"clear", "id":4})).await;
        let cleared = receive_session_id(&mut reader).await;
        assert_ne!(cleared, id);
        for session_id in [&id, &child, &cleared] {
            let saved = crate::session::Session::load(session_id).unwrap();
            assert_eq!(saved.working_dir.as_deref(), root.to_str());
            assert_eq!(saved.visible_conversation_message_count(), 0);
        }
        drop((reader, writer));
        task.await.unwrap().unwrap();
    }
}

#[tokio::test]
async fn mobile_execution_rejects_creation_before_handoff_if_snapshot_fails() {
    let _lock = crate::storage::lock_test_env();
    let home = IsolatedReloadRecoveryEnv::new();
    let _mode = jcode_env::EnvVarGuard::set("JCODE_MOBILE_EXECUTION", "1");
    std::fs::write(home._home.path().join("sessions"), b"not a directory").unwrap();
    let (task, mut reader, mut writer) = connect_fresh();
    send(
        &mut writer,
        json!({"type":"subscribe", "id":5, "working_dir":home._home.path(), "continue_on_disconnect":true}),
    )
    .await;
    loop {
        match receive(&mut reader).await {
            ServerEvent::Error { id: 5, message, .. } => {
                assert!(
                    message.contains("persist new execution session"),
                    "{message}"
                );
                break;
            }
            ServerEvent::SessionId { .. } | ServerEvent::Done { id: 5 } => {
                panic!("acknowledged an unsaved session")
            }
            _ => {}
        }
    }
    drop((reader, writer));
    task.await.unwrap().unwrap();
}

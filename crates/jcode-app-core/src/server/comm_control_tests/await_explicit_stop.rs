// Purpose: Stop a peer by resolved ID during an all-members wait and check persisted terminal labels.
// Invariants: Distinguish explicit stop evidence from missing or nonterminal session state.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/comm_control_tests/await_explicit_stop.rs
// ├── crates/jcode-app-core/src/server/await_members_state.rs
// ├── crates/jcode-app-core/src/server/comm_await.rs
// ├── crates/jcode-app-core/src/server/comm_await/status.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests.rs
// ├── crates/jcode-app-core/src/server/comm_session_stop.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/swarm_event_history.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── external: std [test]
// └── external: tokio [test]
#[tokio::test]
async fn await_members_pending_all_observes_explicit_stop_by_resolved_id() {
    use crate::server::reload_recovery as store;
    let (_env, dir) = RuntimeEnvGuard::new();
    let _home = jcode_env::EnvVarGuard::set("JCODE_HOME", dir.path());
    let owner = "session_owner_123_abc";
    let peer = "session_duck_456_def";
    // A reload cut the worker's turn and nothing continued it yet.
    let directive = crate::tool::selfdev::ReloadRecoveryDirective {
        continuation_message: "continue".into(),
        ..Default::default()
    };
    let role = store::ReloadRecoveryRole::Headless;
    store::persist_intent("reload-1", peer, role, directive, "reload").unwrap();
    let swarm = "stop-test";
    let mut worker = owned_member(peer, swarm, "running", owner);
    worker.friendly_name = Some("duck".into());
    let members = Arc::new(RwLock::new(HashMap::from([
        (owner.into(), member(owner, swarm, "ready")),
        (peer.into(), worker),
    ])));
    let swarms = Arc::new(RwLock::new(HashMap::from([(
        swarm.into(),
        HashSet::from([owner.into(), peer.into()]),
    )])));
    let (events, _) = broadcast::channel(16);
    let (tx, mut rx) = mpsc::unbounded_channel();
    let runtime = AwaitMembersRuntime::default();
    for (id, targets) in [(1, vec![peer.into()]), (3, vec![])] {
        handle_comm_await_members(
            id,
            owner.into(),
            vec!["stopped".into()],
            targets,
            Some("all".into()),
            Some(60),
            false,
            false,
            false,
            CommAwaitMembersContext {
                client_event_tx: &tx,
                swarm_members: &members,
                swarms_by_id: &swarms,
                swarm_event_tx: &events,
                await_members_runtime: &runtime,
            },
        )
        .await;
    }
    tokio::task::yield_now().await;
    assert!(rx.try_recv().is_err());
    let (stop_tx, mut stop_rx) = mpsc::unbounded_channel();
    crate::server::comm_session::handle_comm_stop(
        2,
        owner.into(),
        "duck".into(),
        false,
        &stop_tx,
        &Arc::new(crate::server::session_manager::SessionManager::new()),
        &members,
        &swarms,
        &Default::default(),
        &Default::default(),
        &Default::default(),
        &Default::default(),
        &Default::default(),
        &Default::default(),
        &events,
        &Default::default(),
        &Default::default(),
    )
    .await;
    assert!(matches!(
        stop_rx.recv().await,
        Some(ServerEvent::Done { id: 2 })
    ));
    assert!(
        !store::has_pending_for_session(peer),
        "whoever opens the stopped worker runs its turn again"
    );
    for _ in 0..2 {
        let Some(ServerEvent::CommAwaitMembersResponse {
            completed,
            members: result,
            ..
        }) = tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .unwrap()
        else {
            panic!("missing await response")
        };
        assert!(completed && result[0].done);
        assert_eq!(
            (&*result[0].session_id, &*result[0].status),
            (peer, "stopped")
        );
    }
    let custom = crate::server::comm_await::awaited_member_statuses(
        owner,
        swarm,
        &[peer.into(), "session_fox_789_ghi".into()],
        &["completed".into()],
        &members,
        &swarms,
    )
    .await;
    assert_eq!(custom[0].status, "stopped");
    assert_eq!(custom[1].status, "unknown");
    assert!(custom.iter().all(|m| !m.done));
    // A rejoin starts a new lifetime. A subsequent ordinary departure
    // must not resurrect the previous lifetime's explicit stop.
    for action in ["joined", "left"] {
        crate::server::swarm::record_swarm_event(
            &Default::default(),
            &Default::default(),
            &events,
            peer.into(),
            None,
            Some(swarm.into()),
            SwarmEventType::MemberChange {
                action: action.into(),
            },
        )
        .await;
    }
    let after_leave = crate::server::comm_await::awaited_member_statuses(
        owner,
        swarm,
        &[peer.into()],
        &["stopped".into()],
        &members,
        &swarms,
    )
    .await;
    assert_eq!(after_leave[0].status, "unknown");
    assert!(!after_leave[0].done);
}

#[test]
fn departed_member_terminal_session_status_resolves_instead_of_unknown() {
    use crate::server::comm_await::terminal_status_label;
    use crate::session::SessionStatus;
    assert_eq!(
        terminal_status_label(&SessionStatus::Crashed { message: None }).as_deref(),
        Some("failed")
    );
    assert_eq!(
        terminal_status_label(&SessionStatus::Error { message: "x".into() }).as_deref(),
        Some("failed")
    );
    assert_eq!(terminal_status_label(&SessionStatus::Closed).as_deref(), Some("stopped"));
    // Active/reloaded may just mean the daemon is restarting: stay unknown.
    assert_eq!(terminal_status_label(&SessionStatus::Active), None);
    assert_eq!(terminal_status_label(&SessionStatus::Reloaded), None);
}

/// Opening a session and finishing a prompt both write the member registry.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn await_reading_a_stalled_session_leaves_the_member_registry_writable() {
    let (_env, home) = RuntimeEnvGuard::new();
    let prev_home = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", home.path());
    let mut gone = crate::session::Session::create(None, None);
    gone.mark_closed();
    gone.save_prepared().unwrap();
    let journal = crate::session::session_journal_path(&gone.id).unwrap();
    let _ = std::fs::remove_file(&journal);
    let made = jcode_env::command("mkfifo").arg(&journal).status().unwrap();
    assert!(made.success());

    let members = Arc::new(RwLock::new(HashMap::new()));
    let (watched, id) = (members.clone(), gone.id.clone());
    let statuses = tokio::spawn(async move {
        crate::server::comm_await::awaited_member_statuses(
            "owner",
            "stall-test",
            &[id],
            &["stopped".into()],
            &watched,
            &Default::default(),
        )
        .await
    });
    // Opening the FIFO for write returns once the await is reading it.
    let open = tokio::task::spawn_blocking(move || {
        std::fs::OpenOptions::new().write(true).open(journal)
    });
    let writer = tokio::time::timeout(Duration::from_secs(5), open).await;
    let writable = tokio::time::timeout(Duration::from_secs(2), members.write())
        .await
        .is_ok();
    let stalled = !statuses.is_finished();
    drop(writer);
    let statuses = tokio::time::timeout(Duration::from_secs(5), statuses).await;
    match prev_home {
        Some(prev) => crate::env::set_var("JCODE_HOME", prev),
        None => crate::env::remove_var("JCODE_HOME"),
    }
    assert!(stalled, "the await did not wait for the journal");
    assert!(writable, "a stalled read held the member registry");
    let statuses = statuses.unwrap().unwrap();
    assert_eq!(statuses[0].status, "stopped");
    assert!(statuses[0].done);
}

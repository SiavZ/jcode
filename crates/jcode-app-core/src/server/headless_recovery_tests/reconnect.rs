// Purpose: Exercise concurrent owner resume, rejected startup, direct-message revival and terminal handoff.
// Invariants: Preserve pending recovery on rejection, reuse the revived runtime and retire the abandoned thread association.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/headless_recovery_tests/reconnect.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/client_api.rs
// ├── crates/jcode-app-core/src/server/client_comm_message.rs
// ├── crates/jcode-app-core/src/server/client_state.rs
// ├── crates/jcode-app-core/src/server/headless_recovery_tests.rs
// ├── crates/jcode-app-core/src/server/live_turn/eligibility.rs
// ├── crates/jcode-app-core/src/server/reload_recovery.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume/tickets.rs
// ├── crates/jcode-app-core/src/server/worker_revive.rs
// ├── crates/jcode-app-core/src/session_env.rs
// ├── crates/jcode-app-core/src/tool/selfdev/mod.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/runtime_activity.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/transport/mod.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [test]
// ├── external: chrono [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[cfg(unix)]
#[tokio::test]
async fn owner_socket_resume_during_startup_does_not_duplicate_worker_turn() -> Result<()> {
    let _lock = crate::storage::lock_test_env();
    let root = tempfile::TempDir::new()?;
    let _env = IsolatedEnv::new(root.path());
    let id = seed_worker("running", false, true)?;
    let mut owner = Session::create(None, Some("socket-owner".to_string()));
    owner.add_message(
        Role::User,
        vec![ContentBlock::Text {
            text: "owner-work-already-finished".to_string(),
            cache_control: None,
        }],
    );
    owner.add_message(
        Role::Assistant,
        vec![ContentBlock::Text {
            text: "owner-finished-marker".to_string(),
            cache_control: None,
        }],
    );
    owner.status = SessionStatus::Closed;
    owner.save()?;
    let mut idle = Session::create(None, Some("idle-before-restart".to_string()));
    idle.save()?;
    persist_swarm_state_snapshot(
        "startup-regression-swarm",
        None,
        Some(&owner.id),
        &[
            member(&id, "running", Some(&owner.id)),
            member(&idle.id, "ready", Some(&owner.id)),
        ],
    );

    let gate = Arc::new(tokio::sync::Semaphore::new(0));
    let provider = Arc::new(RecordingProvider {
        gate: Some(gate.clone()),
        ..Default::default()
    });
    // Keep Unix socket names short enough for macOS sun_path.
    let socket_path = root.path().join("s");
    let debug_path = root.path().join("d");
    let server = Server::new_with_paths(provider.clone(), socket_path.clone(), debug_path);
    let listener = crate::transport::Listener::bind(&server.socket_path)?;
    let debug_listener = crate::transport::Listener::bind(&server.debug_socket_path)?;
    let (runtime, main_handle, debug_handle) = server
        .finish_startup_after_bind(listener, debug_listener, Instant::now())
        .await;

    let result: Result<()> = async {
        tokio::time::timeout(Duration::from_secs(120), async {
            while provider.calls() == 0 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("startup must enter the gated worker provider request");
        let mut client = Client::connect_with_path(socket_path).await?;
        // Stateful ResumeSession is rejected before a Subscribe carrying cwd.
        let subscribe_id = client
            .subscribe_with_info(
                Some(root.path().to_string_lossy().into_owned()),
                Some(false),
                None,
                false,
                false,
            )
            .await?;
        tokio::time::timeout(Duration::from_secs(120), async {
            loop {
                match client.read_event().await? {
                    crate::protocol::ServerEvent::Done { id } if id == subscribe_id => break,
                    crate::protocol::ServerEvent::Error { id, message, .. }
                        if id == subscribe_id =>
                    {
                        anyhow::bail!("fixture subscribe: {message}")
                    }
                    _ => {}
                }
            }
            Ok::<_, anyhow::Error>(())
        })
        .await??;
        let mut idle_notices = 0usize;
        // Repeated real resume requests while startup continuation is in flight.
        // No synthetic owner-handler invocation or direct registry insertion.
        for _ in 0..3 {
            let request_id = client
                .resume_session_with_options(&owner.id, true, true)
                .await?;
            tokio::time::timeout(Duration::from_secs(120), async {
                loop {
                    match client.read_event().await? {
                        crate::protocol::ServerEvent::Done { id } if id == request_id => break,
                        crate::protocol::ServerEvent::Error { id, message, .. }
                            if id == request_id =>
                        {
                            anyhow::bail!("fixture owner resume: {message}")
                        }
                        crate::protocol::ServerEvent::Notification { message, .. }
                            if message.contains(&idle.id) && message.contains("not restored") =>
                        {
                            idle_notices += 1
                        }
                        _ => {}
                    }
                }
                Ok::<_, anyhow::Error>(())
            })
            .await??;
        }
        assert_eq!(
            provider.calls(),
            1,
            "owner resume must not enqueue a second continuation or restart the owner turn"
        );
        gate.add_permits(4);
        assert_eq!(wait_terminal(&server, &id).await, "ready");
        // All resume Done replies were drained while the worker was gated.
        assert_eq!(provider.calls(), 1);
        assert_eq!(
            server.swarm_state.members.read().await[&idle.id].status,
            "stopped"
        );
        // A later resume's stream drains the preceding post-Done notice.
        assert_eq!(
            idle_notices, 1,
            "owner attach must deliver exactly one idle-worker notice"
        );
        Ok(())
    }
    .await;
    gate.add_permits(4);
    runtime.shutdown().await;
    main_handle.await?;
    debug_handle.await?;
    result
}

#[tokio::test]
async fn rejected_startup_launch_keeps_recovery_reminder_for_retry() -> Result<()> {
    let _lock = crate::storage::lock_test_env();
    for waiting in [false, true] {
        let root = tempfile::TempDir::new()?;
        let _env = IsolatedEnv::new(root.path());
        let id = seed_worker("running", false, true)?;
        let reminder = "durable-rejected-recovery-marker";
        reload_recovery::persist_intent(
            "rejected-startup-launch",
            &id,
            reload_recovery::ReloadRecoveryRole::InterruptedPeer,
            crate::tool::selfdev::ReloadRecoveryDirective {
                reconnect_notice: None,
                continuation_message: reminder.to_string(),
                ..Default::default()
            },
            "rejected startup regression",
        )?;
        if waiting {
            let state = usage_limit_resume::ResumeState {
                session_id: id.clone(),
                generation: "rejected-provider-wait".into(),
                resume_at: chrono::Utc::now() - chrono::Duration::seconds(1),
                quota_resumes_used: 1,
                overload_resumes_used: 0,
                kind: usage_limit_resume::ResumeKind::UsageLimit,
                system_reminder: Some(reminder.to_string()),
                in_flight: false,
                transcript: None,
                ran_tools: None,
                open_calls: None,
                margin: Default::default(),
                terminal: false,
            };
            let name: String = id
                .as_bytes()
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect();
            let path = crate::storage::jcode_dir()?
                .join("provider-waits")
                .join(format!("{name}.json"));
            std::fs::create_dir_all(path.parent().unwrap())?;
            crate::storage::write_json(&path, &state)?;
        }
        let provider = Arc::new(RecordingProvider::default());
        let server = Server::new(provider.clone());
        let transfer = crate::runtime_activity::global()
            .try_idle_sessions(&std::collections::BTreeSet::from([id.clone()]))
            .expect("idle worker can be fenced for transfer");
        server.recover_headless_sessions_on_startup().await;
        assert_eq!(provider.calls(), 0, "transfer must reject the launch");
        assert!(
            reload_recovery::has_pending_for_session(&id),
            "a rejected turn must not acknowledge the durable reminder"
        );
        drop(transfer);
        drop(server);

        let retry = Server::new(provider.clone());
        retry.recover_headless_sessions_on_startup().await;
        assert_eq!(wait_terminal(&retry, &id).await, "ready");
        assert_eq!(provider.calls(), 1);
        assert!(!reload_recovery::has_pending_for_session(&id));
        let requests = provider.requests.lock().unwrap();
        assert!(requests[0].iter().any(|message| {
            message.content.iter().any(
                |block| matches!(block, ContentBlock::Text { text, .. } if text.contains(reminder)),
            )
        }));
    }
    Ok(())
}

#[tokio::test]
async fn idle_unloaded_worker_wakes_from_dm_after_restart() -> Result<()> {
    // Revival has one process-global context, just as a restarted daemon does.
    if jcode_env::var_os("JCODE_IDLE_WORKER_WAKE_PROBE").is_none() {
        let output = jcode_env::command(std::env::current_exe()?)
            .args([
                "server::headless_recovery_tests::idle_unloaded_worker_wakes_from_dm_after_restart",
                "--exact",
                "--nocapture",
                "--test-threads=1",
            ])
            .env("JCODE_IDLE_WORKER_WAKE_PROBE", "1")
            .output()?;
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return Ok(());
    }
    let _lock = crate::storage::lock_test_env();
    let root = tempfile::TempDir::new()?;
    let _env = IsolatedEnv::new(root.path());
    let id = seed_worker("ready", false, false)?;
    let mut saved = Session::load(&id)?;
    saved.add_message(
        Role::Assistant,
        vec![ContentBlock::Text {
            text: "previous completed response".into(),
            cache_control: None,
        }],
    );
    saved.save()?;
    let provider = Arc::new(RecordingProvider::default());
    let server = Server::new(provider.clone());
    crate::server::worker_revive::register_context(
        crate::server::worker_revive::WorkerReviveContext {
            provider: provider.clone(),
            sessions: server.sessions.clone(),
            mcp_pool: server.mcp_pool.clone(),
            shutdown_signals: server.shutdown_signals.clone(),
            soft_interrupt_queues: server.soft_interrupt_queues.clone(),
        },
    );
    server.recover_headless_sessions_on_startup().await;
    assert!(
        server.sessions.read().await.is_empty(),
        "ready workers stay unloaded at startup"
    );
    assert_eq!(
        server.swarm_state.members.read().await[&id].status,
        "stopped"
    );
    assert_eq!(provider.calls(), 0);

    for status in ["stopped", "completed", "done", "suspended", "paused"] {
        server
            .swarm_state
            .members
            .write()
            .await
            .get_mut(&id)
            .unwrap()
            .status = status.into();
        assert!(
            crate::server::live_turn::idle_live_agent(
                &id,
                &server.sessions,
                &server.swarm_state.members
            )
            .await
            .is_none()
        );
        assert!(
            server.sessions.read().await.is_empty(),
            "must not revive {status}"
        );
    }
    // A reactivated member can be ready before its runtime is lazily loaded.
    server
        .swarm_state
        .members
        .write()
        .await
        .get_mut(&id)
        .unwrap()
        .status = "ready".into();
    let pending = usage_limit_resume::register_pending_resume(&id);
    assert!(
        crate::server::live_turn::idle_live_agent(
            &id,
            &server.sessions,
            &server.swarm_state.members
        )
        .await
        .is_none()
    );
    assert!(
        server.sessions.read().await.is_empty(),
        "a provider wait owns its continuation"
    );
    drop(pending);

    let sender = "recovery-owner";
    server
        .swarm_state
        .members
        .write()
        .await
        .insert(sender.into(), member(sender, "ready", None));
    server
        .swarm_state
        .swarms_by_id
        .write()
        .await
        .entry("startup-regression-swarm".into())
        .or_default()
        .insert(sender.into());
    let (tx, mut rx) = mpsc::unbounded_channel();
    crate::server::client_comm_message::handle_comm_message(
        73,
        sender.into(),
        "idle-worker-wake-marker".into(),
        Some(id.clone()),
        None,
        Some(crate::protocol::CommDeliveryMode::Wake),
        None,
        None,
        None,
        false,
        &tx,
        &server.sessions,
        &server.soft_interrupt_queues,
        &server.swarm_state.members,
        &server.swarm_state.swarms_by_id,
        &server.channel_subscriptions,
        &server.event_history,
        &server.event_counter,
        &server.swarm_event_tx,
        &server.client_connections,
    )
    .await;
    assert!(matches!(rx.try_recv(), Ok(ServerEvent::Done { id: 73 })));
    let revived = server
        .sessions
        .read()
        .await
        .get(&id)
        .cloned()
        .expect("wake delivery must restore the idle worker");
    assert!(
        crate::server::client_state::agent_provider(&revived).is_some(),
        "revived workers retain their provider handle for account refresh"
    );
    assert_eq!(wait_terminal(&server, &id).await, "ready");
    assert_eq!(
        provider.calls(),
        1,
        "the acknowledged wake must execute exactly once"
    );
    let requests = provider.requests.lock().unwrap();
    for marker in [
        "original-work-marker",
        "previous completed response",
        "idle-worker-wake-marker",
    ] {
        assert!(
            requests[0].iter().any(|message| message.content.iter().any(
                |block| matches!(block, ContentBlock::Text { text, .. } if text.contains(marker))
            )),
            "restored turn must preserve {marker}"
        );
    }
    Ok(())
}

/// T3 closed the session, then the user resumed it in another client (the
/// TUI): a later completion must not be posted to the abandoned T3 thread.
#[cfg(unix)]
#[tokio::test]
async fn resuming_without_t3_env_forgets_the_sessions_t3_thread() -> Result<()> {
    let _lock = crate::storage::lock_test_env();
    let root = tempfile::TempDir::new()?;
    let _env = IsolatedEnv::new(root.path());
    let mut session = Session::create(None, Some("left-t3".to_string()));
    session.save()?;
    crate::session_env::record_t3_host_env(
        &session.id,
        &HashMap::from([("T3CODE_THREAD_ID".to_string(), "abandoned".to_string())]),
    );

    let provider = Arc::new(RecordingProvider::default());
    let socket_path = root.path().join("s");
    let server =
        Server::new_with_paths(provider.clone(), socket_path.clone(), root.path().join("d"));
    let listener = crate::transport::Listener::bind(&server.socket_path)?;
    let debug_listener = crate::transport::Listener::bind(&server.debug_socket_path)?;
    let (runtime, main_handle, debug_handle) = server
        .finish_startup_after_bind(listener, debug_listener, Instant::now())
        .await;
    let result: Result<()> = async {
        let mut client = Client::connect_with_path(socket_path).await?;
        let cwd = Some(root.path().to_string_lossy().into_owned());
        let subscribe_id = client
            .subscribe_with_info(cwd, Some(false), None, false, false)
            .await?;
        wait_done(&mut client, subscribe_id).await?;
        assert!(
            crate::session_env::t3_host_env(&session.id).is_some(),
            "attaching to another session keeps this one's thread"
        );
        let resume_id = client.resume_session(&session.id).await?;
        wait_done(&mut client, resume_id).await?;
        assert_eq!(crate::session_env::t3_host_env(&session.id), None);
        Ok(())
    }
    .await;
    crate::session_env::record_t3_host_env(&session.id, &HashMap::new());
    runtime.shutdown().await;
    main_handle.await?;
    debug_handle.await?;
    result
}

#[cfg(unix)]
async fn wait_done(client: &mut Client, request_id: u64) -> Result<()> {
    // An attach runs `git status` in this checkout: seconds on a busy machine.
    tokio::time::timeout(Duration::from_secs(120), async {
        loop {
            match client.read_event().await? {
                crate::protocol::ServerEvent::Done { id } if id == request_id => return Ok(()),
                crate::protocol::ServerEvent::Error { id, message, .. } if id == request_id => {
                    anyhow::bail!("request {request_id}: {message}")
                }
                _ => {}
            }
        }
    })
    .await?
}

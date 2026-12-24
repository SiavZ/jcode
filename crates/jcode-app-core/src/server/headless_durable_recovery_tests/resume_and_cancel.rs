// Purpose: Check manual resume, stop, later quota waits and rejected launches against persisted assignments.
// Invariants: One owner completes the plan once. Cancellation survives restart and rejected work stays with the caller.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/headless_durable_recovery_tests/resume_and_cancel.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/headless_durable_recovery_tests.rs
// ├── crates/jcode-app-core/src/server/live_turn.rs
// ├── crates/jcode-app-core/src/server/live_turn/wake.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/swarm_turn_cancel.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume/tickets.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn manual_resume_all_completes_original_assigned_plan_once() -> Result<()> {
    let _lock = crate::storage::lock_test_env();
    let root = tempfile::tempdir()?;
    let _env = IsolatedEnv::new(root.path());
    let id = seed("running", false, true)?;
    let provider = Arc::new(RecordingProvider::default());
    let server = Server::new(provider.clone());
    let registry = Registry::new(provider.clone()).await;
    let session = Session::load(&id)?;
    let agent = Arc::new(tokio::sync::Mutex::new(
        crate::agent::Agent::new_with_session(provider.clone(), registry, session, None),
    ));
    server
        .sessions
        .write_for_test()
        .await
        .insert(id.clone(), agent);
    assert_eq!(resume_all(&server).await, 1);
    assert_eq!(resume_all(&server).await, 0);
    wait_status(&server, &id, "ready").await;
    assert_eq!(provider.calls(), 1);
    let version = {
        let plans = server.swarm_state.plans.read().await;
        assert_eq!(plans[SWARM].items[0].status, "done");
        assert_eq!(
            plans[SWARM].items[0].assigned_to.as_deref(),
            Some(id.as_str())
        );
        plans[SWARM].version
    };
    assert_eq!(resume_all(&server).await, 0);
    assert_eq!(
        server.swarm_state.plans.read().await[SWARM].version,
        version
    );
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn cancelled_startup_wait_stays_stopped_in_fresh_server_from_disk() -> Result<()> {
    let _lock = crate::storage::lock_test_env();
    let root = tempfile::tempdir()?;
    let _env = IsolatedEnv::new(root.path());
    let id = seed("rate_limited", true, true)?;
    let provider = Arc::new(RecordingProvider::default());
    let server = Server::new(provider.clone());
    server.recover_headless_sessions_on_startup().await;
    wait_status(&server, &id, "rate_limited").await;
    let stopped = crate::server::swarm::cancel_spawned_descendant_turns(
        "durable-owner",
        &server.swarm_state.members,
        &server.swarm_state.swarms_by_id,
        Some(&server.event_history),
        Some(&server.event_counter),
        Some(&server.swarm_event_tx),
    )
    .await;
    assert_eq!(stopped, vec![id.clone()]);
    assert!(usage_limit_resume::pending_state(&id)?.is_none());
    assert_eq!(
        server.swarm_state.members.read().await[&id].status,
        "stopped"
    );
    let restarted = Server::new(provider.clone());
    assert_eq!(
        restarted.swarm_state.members.read().await[&id].status,
        "stopped",
        "cancellation must commit the member lifecycle, not just delete the quota timer"
    );
    restarted.recover_headless_sessions_on_startup().await;
    tokio::time::advance(Duration::from_secs(7210)).await;
    settle().await;
    assert_eq!(
        provider.calls(),
        0,
        "a new daemon must never revive cancelled durable work"
    );
    assert!(!restarted.sessions.read().await.contains_key(&id));
    assert_eq!(
        restarted.swarm_state.plans.read().await[SWARM].items[0]
            .assigned_to
            .as_deref(),
        Some(id.as_str()),
        "cancellation persistence must not discard the original plan"
    );
    assert_ne!(
        restarted.swarm_state.plans.read().await[SWARM].items[0].status,
        "done"
    );
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn quota_on_later_generic_wake_survives_ready_snapshot_from_prior_recovery() -> Result<()> {
    let _lock = crate::storage::lock_test_env();
    let root = tempfile::tempdir()?;
    let _env = IsolatedEnv::new(root.path());
    let id = seed("running", false, false)?;
    let provider = Arc::new(RecordingProvider::default());
    let first_id = id.clone();
    let first_provider = provider.clone();
    // Dropping this runtime models daemon death. Keeping its waiting task alive
    // would instead test explicit ownership supersession, which clears the wait.
    let deadline = std::thread::spawn(move || -> Result<_> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .start_paused(true)
            .build()?;
        runtime.block_on(async move {
            let server = Server::new(first_provider);
            server.recover_headless_sessions_on_startup().await;
            wait_status(&server, &first_id, "ready").await;
            let agent = server.sessions.read().await[&first_id].clone();
            drop(agent.lock().await);
            let context = crate::server::live_turn::LiveTurnSwarmContext::new(
                &server.swarm_state.members,
                &server.swarm_state.swarms_by_id,
                &server.event_history,
                &server.event_counter,
                &server.swarm_event_tx,
            );
            assert!(
                crate::server::live_turn::run_live_turn_if_idle(
                    &first_id,
                    "followup-quota-wake",
                    None,
                    &server.sessions,
                    context
                )
                .await
            );
            wait_status(&server, &first_id, "rate_limited").await;
            Ok(usage_limit_resume::pending_state(&first_id)?
                .unwrap()
                .resume_at)
        })
    })
    .join()
    .expect("first daemon fixture panicked")?;
    assert_eq!(provider.calls(), 2);
    let restarted = Server::new(provider.clone());
    assert_ne!(
        restarted.swarm_state.members.read().await[&id].status,
        "stopped",
        "generic wake start must replace the prior durable ready status"
    );
    restarted.recover_headless_sessions_on_startup().await;
    wait_status(&restarted, &id, "rate_limited").await;
    settle().await;
    assert_eq!(
        provider.calls(),
        2,
        "restored later wake must keep waiting for its original deadline"
    );
    assert_eq!(
        usage_limit_resume::pending_state(&id)?.unwrap().resume_at,
        deadline
    );
    crate::server::swarm::cancel_spawned_descendant_turns(
        "durable-owner",
        &restarted.swarm_state.members,
        &restarted.swarm_state.swarms_by_id,
        Some(&restarted.event_history),
        Some(&restarted.event_counter),
        Some(&restarted.swarm_event_tx),
    )
    .await;
    assert!(usage_limit_resume::pending_state(&id)?.is_none());
    Ok(())
}

#[tokio::test]
async fn manual_resume_all_stop_during_assignment_capture_never_runs_orphan() -> Result<()> {
    let _lock = crate::storage::lock_test_env();
    let root = tempfile::tempdir()?;
    let _env = IsolatedEnv::new(root.path());
    let id = seed("running", false, true)?;
    let provider = Arc::new(RecordingProvider::default());
    let server = Server::new(provider.clone());
    let registry = Registry::new(provider.clone()).await;
    let session = Session::load(&id)?;
    let agent = Arc::new(tokio::sync::Mutex::new(
        crate::agent::Agent::new_with_session(provider.clone(), registry, session, None),
    ));
    server
        .sessions
        .write_for_test()
        .await
        .insert(id.clone(), agent.clone());
    let plans = server.swarm_state.plans.write().await;
    let request = resume_all(&server);
    tokio::pin!(request);
    tokio::select! {
        _ = &mut request => panic!("manual resume must wait for original assignment capture"),
        _ = async {
            loop {
                if agent.try_lock().is_err() { break; }
                tokio::task::yield_now().await;
            }
        } => {}
    }
    assert!(remove_session_entry(&server.sessions, &id).await.is_some());
    server.swarm_state.members.write().await.remove(&id);
    drop(plans);
    assert_eq!(request.await, 0);
    settle().await;
    assert_eq!(provider.calls(), 0);
    Ok(())
}

#[tokio::test]
async fn rejected_live_turn_launch_reports_false_so_callers_keep_the_message() -> Result<()> {
    let _lock = crate::storage::lock_test_env();
    let root = tempfile::tempdir()?;
    let _env = IsolatedEnv::new(root.path());
    let id = seed("running", false, false)?;
    let provider = Arc::new(RecordingProvider::default());
    let server = Server::new(provider.clone());
    server.recover_headless_sessions_on_startup().await;
    wait_status(&server, &id, "ready").await;
    // The agent mutex is free (the idle check passes), but another owner
    // holds the turn reservation, so the launch itself must be rejected.
    let agent = server.sessions.read().await[&id].clone();
    let lease = agent.lock().await.claim_server_turn()?;
    let calls_before = provider.calls();
    let context = crate::server::live_turn::LiveTurnSwarmContext::new(
        &server.swarm_state.members,
        &server.swarm_state.swarms_by_id,
        &server.event_history,
        &server.event_counter,
        &server.swarm_event_tx,
    );
    assert!(
        !crate::server::live_turn::run_live_turn_if_idle(
            &id,
            "must-not-be-dropped",
            None,
            &server.sessions,
            context
        )
        .await,
        "a rejected launch must report false so the caller saves the message"
    );
    settle().await;
    assert_eq!(provider.calls(), calls_before, "no turn may start");
    drop(lease);
    Ok(())
}

/// A limited turn whose retry was already sent when the daemon died.
fn seed_sent_retry() -> Result<String> {
    let id = seed("running", true, true)?;
    let mut state = usage_limit_resume::pending_state(&id)?.unwrap();
    state.in_flight = true;
    let name: String = id.bytes().map(|byte| format!("{byte:02x}")).collect();
    let waits = crate::storage::jcode_dir()?.join("provider-waits");
    crate::storage::write_json(&waits.join(format!("{name}.json")), &state)?;
    Ok(id)
}

#[tokio::test(start_paused = true)]
async fn startup_continues_a_sent_retry_instead_of_sending_it_again() -> Result<()> {
    let _lock = crate::storage::lock_test_env();
    let root = tempfile::tempdir()?;
    let _env = IsolatedEnv::new(root.path());
    let id = seed_sent_retry()?;
    let provider = Arc::new(RecordingProvider::default());
    let server = Server::new(provider.clone());
    server.recover_headless_sessions_on_startup().await;
    tokio::time::advance(Duration::from_secs(7210)).await;
    wait_status(&server, &id, "ready").await;
    assert_eq!(provider.calls(), 1);
    let sent = provider.0.lock().unwrap()[0].clone();
    let last = format!("{:?}", sent.last().unwrap());
    assert!(last.contains("interrupted"), "sent as it was: {last}");
    assert!(last.contains("preserved original reminder"), "{last}");
    assert!(usage_limit_resume::pending_state(&id)?.is_none());
    Ok(())
}

/// The next daemon takes the cut retry over and dies before its turn starts.
#[tokio::test(start_paused = true)]
async fn a_second_stop_keeps_the_reminder_of_a_sent_retry() -> Result<()> {
    let _lock = crate::storage::lock_test_env();
    let root = tempfile::tempdir()?;
    let _env = IsolatedEnv::new(root.path());
    let id = seed_sent_retry()?;
    let provider = Arc::new(RecordingProvider::default());
    let first = provider.clone();
    std::thread::spawn(move || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .start_paused(true)
            .build()
            .unwrap()
            .block_on(async move {
                Server::new(first)
                    .recover_headless_sessions_on_startup()
                    .await
            })
    })
    .join()
    .expect("first daemon panicked");
    assert_eq!(provider.calls(), 0, "the first daemon died before its turn");
    assert!(usage_limit_resume::pending_state(&id)?.is_none());

    let second = Server::new(provider.clone());
    second.recover_headless_sessions_on_startup().await;
    wait_status(&second, &id, "ready").await;
    let third = Server::new(provider.clone());
    third.recover_headless_sessions_on_startup().await;
    settle().await;
    assert_eq!(provider.calls(), 1, "continued once");
    let sent = format!("{:?}", provider.0.lock().unwrap()[0].last().unwrap());
    let kept = sent.matches("preserved original reminder").count();
    assert_eq!(kept, 1, "{sent}");
    Ok(())
}

/// A worker killed while parked: the request that failed had run a tool. With
/// its result saved the worker goes on from it, else nothing is sent again.
#[tokio::test(start_paused = true)]
async fn startup_sends_a_marked_wait_only_after_a_saved_tool_result() -> Result<()> {
    let _lock = crate::storage::lock_test_env();
    for saved in [false, true] {
        let root = tempfile::tempdir()?;
        let _env = IsolatedEnv::new(root.path());
        let id = seed("rate_limited", true, false)?;
        if saved {
            let mut session = Session::load(&id)?;
            let (tool_use_id, name) = ("t1".to_string(), "bash".to_string());
            let call = ContentBlock::ToolUse {
                id: tool_use_id.clone(),
                name,
                input: serde_json::json!({}),
                thought_signature: None,
            };
            let result = ContentBlock::ToolResult {
                tool_use_id,
                content: "deployed".into(),
                is_error: None,
            };
            session.add_message(Role::Assistant, vec![call]);
            session.add_message(Role::User, vec![result]);
            session.save()?;
        }
        let mut state = usage_limit_resume::pending_state(&id)?.unwrap();
        state.ran_tools = Some(true);
        drop(usage_limit_resume::register_durable_resume(&state, None)?);
        let provider = Arc::new(RecordingProvider::default());
        let server = Server::new(provider.clone());
        server.recover_headless_sessions_on_startup().await;
        settle().await;
        tokio::time::advance(Duration::from_secs(7210)).await;
        wait_status(&server, &id, if saved { "ready" } else { "failed" }).await;
        assert_eq!(provider.calls(), usize::from(saved), "saved={saved}");
        assert!(usage_limit_resume::pending_state(&id)?.is_none());
        // The next daemon sends nothing either.
        let server = Server::new(provider.clone());
        server.recover_headless_sessions_on_startup().await;
        settle().await;
        assert_eq!(provider.calls(), usize::from(saved), "saved={saved}");
    }
    Ok(())
}

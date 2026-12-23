// Purpose: Check quiet turns, bounded policy handling, denials, cancellation and interrupted streams.
// Invariants: Preserve no-replay receipts and prevent automatic continuation from taking priority over user input.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/runtime_ssh_loops_tests/interruption.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server/runtime_ssh_loops/commands.rs
// ├── crates/jcode-app-core/src/server/runtime_ssh_loops/followups.rs
// ├── crates/jcode-app-core/src/server/runtime_ssh_loops_tests.rs
// ├── crates/jcode-app-core/src/server/turn_failover_helpers_01.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn deliberate_empty_reply_starts_no_daemon_continuation() {
    let _lock = crate::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _restore = RestoreHome(jcode_env::var_os("JCODE_HOME"));
    crate::env::set_var("JCODE_HOME", home.path());
    crate::config::Config::invalidate_cache();
    let provider = RecordingProvider {
        no_reply_turns: 1,
        ..Default::default()
    };
    let mut agent = Agent::new_with_initial_working_dir(
        Arc::new(provider.clone()),
        crate::tool::Registry::empty(),
        home.path().to_str(),
    );
    let session_id = agent.session_id().to_string();
    todo::save_todos(&session_id, &open_snapshot().todos).unwrap();
    control(&session_id, "poke", &["on".into()])
        .unwrap()
        .unwrap();
    let (tx, mut rx) = mpsc::unbounded_channel();
    crate::server::turn_failover::process_locked_message_with_server_failover(
        &mut agent,
        "provider wake",
        Vec::new(),
        None,
        tx,
    )
    .await
    .unwrap();
    assert_eq!(provider.calls.load(Ordering::SeqCst), 1, "no poke request");
    while let Ok(event) = rx.try_recv() {
        if let ServerEvent::Notification { from_name, .. } = event {
            assert_ne!(from_name.as_deref(), Some("daemon continuation"));
        }
    }
}

#[tokio::test]
async fn quiet_wake_after_real_reply_keeps_daemon_continuation() {
    let _lock = crate::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _restore = RestoreHome(jcode_env::var_os("JCODE_HOME"));
    crate::env::set_var("JCODE_HOME", home.path());
    crate::config::Config::invalidate_cache();
    let provider = RecordingProvider {
        trailing_no_reply: true,
        ..Default::default()
    };
    let mut agent = Agent::new_with_initial_working_dir(
        Arc::new(provider.clone()),
        crate::tool::Registry::empty(),
        home.path().to_str(),
    );
    let session_id = agent.session_id().to_string();
    todo::save_todos(&session_id, &open_snapshot().todos).unwrap();
    control(&session_id, "poke", &["on".into()])
        .unwrap()
        .unwrap();
    let (tx, _rx) = mpsc::unbounded_channel();
    crate::server::turn_failover::process_locked_message_with_server_failover(
        &mut agent,
        "user prompt",
        Vec::new(),
        None,
        tx,
    )
    .await
    .unwrap();
    assert!(!agent.last_turn_no_reply());
    assert!(
        provider.calls.load(Ordering::SeqCst) > 1,
        "the real reply is poked"
    );
}

#[tokio::test]
async fn cyber_policy_budget_spans_todo_pokes_but_not_new_user_requests() {
    use crate::server::turn_failover::process_locked_message_with_server_failover as run;
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let provider = RecordingProvider {
        policy_failures: &[2, 4, 5],
        ..Default::default()
    };
    let mut agent = Agent::new(Arc::new(provider.clone()), crate::tool::Registry::empty());
    initialize_remote_session(agent.session_id(), true).unwrap();
    todo::save_todos(agent.session_id(), &open_snapshot().todos).unwrap();
    let (tx, _rx) = mpsc::unbounded_channel();

    // The user turn succeeds. Two normal todo pokes are flagged, with a
    // successful policy reminder between them. Only the first gets a nudge.
    let error = run(&mut agent, "start", vec![], None, tx.clone())
        .await
        .unwrap_err();
    assert!(error.to_string().contains("flagged on call 4"), "{error}");
    assert_eq!(provider.calls.load(Ordering::SeqCst), 4);
    todo::save_todos(agent.session_id(), &[]).unwrap();
    run(&mut agent, "next task", vec![], None, tx)
        .await
        .unwrap();
    assert_eq!(provider.calls.load(Ordering::SeqCst), 6);
}

#[tokio::test]
async fn cyber_policy_does_not_resend_visible_input_to_native_agent_loops() {
    use crate::server::turn_failover::process_locked_message_with_server_failover as run;
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let provider = RecordingProvider {
        policy_failures: &[1],
        owns_agent_loop: true,
        ..Default::default()
    };
    let mut agent = Agent::new(Arc::new(provider.clone()), crate::tool::Registry::empty());
    initialize_remote_session(agent.session_id(), true).unwrap();
    let (tx, _rx) = mpsc::unbounded_channel();
    let error = run(&mut agent, "start", vec![], None, tx)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("flagged on call 1"), "{error}");
    assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn cyber_policy_poke_yields_to_interrupts_and_no_replay_receipts() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let provider = RecordingProvider {
        policy_failures: &[1],
        ..Default::default()
    };
    let mut agent = Agent::new(Arc::new(provider), crate::tool::Registry::empty());
    initialize_remote_session(agent.session_id(), true).unwrap();
    let policy = agent.run_once_capture("start").await.unwrap_err();
    assert_eq!(agent.last_message_role(), Some(Role::User));
    let lease = agent.claim_server_turn().unwrap();
    agent.queue_soft_interrupt(
        "redirect".into(),
        vec![],
        false,
        jcode_agent_runtime::SoftInterruptSource::User,
    );
    assert!(!reserve_policy_poke(&agent, &lease, &policy).unwrap());
    agent.soft_interrupt_queue().lock().unwrap().clear();
    let unknown =
        anyhow::anyhow!("invalid_request (cyber_policy): hosted turn outcome unknown: tool");
    assert!(!reserve_policy_poke(&agent, &lease, &unknown).unwrap());
    assert!(reserve_policy_poke(&agent, &lease, &policy).unwrap());
    agent.request_graceful_shutdown();
    assert!(!reserve_policy_poke(&agent, &lease, &policy).unwrap());
}

#[tokio::test]
async fn cancelled_session_does_not_restart_for_unfinished_todos() {
    let _lock = crate::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _restore = RestoreHome(jcode_env::var_os("JCODE_HOME"));
    crate::env::set_var("JCODE_HOME", home.path());
    crate::config::Config::invalidate_cache();
    let provider = RecordingProvider::default();
    let mut agent = Agent::new_with_initial_working_dir(
        Arc::new(provider.clone()),
        crate::tool::Registry::empty(),
        home.path().to_str(),
    );
    let session_id = agent.session_id().to_string();
    *provider.progress_session.lock().unwrap() = Some(session_id.clone());
    todo::save_todos(&session_id, &open_snapshot().todos).unwrap();
    agent.request_graceful_shutdown();
    let (tx, mut rx) = mpsc::unbounded_channel();
    run_followups(&mut agent, tx).await.unwrap();
    assert_eq!(provider.calls.load(Ordering::SeqCst), 0);
    assert_eq!(
        read_state(&state_path(&session_id).unwrap()).unwrap().turns,
        0
    );
    assert!(
        matches!(rx.try_recv(), Ok(ServerEvent::Notification { message, .. }) if message.contains("turn was interrupted"))
    );
    assert!(rx.try_recv().is_err());
}

#[tokio::test]
async fn provider_denial_stops_auto_pokes_only_until_new_user_input() {
    use crate::server::turn_failover::process_locked_message_with_server_failover as run;
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let provider = RecordingProvider {
        deny_first_tool: true,
        ..Default::default()
    };
    let mut agent = Agent::new(Arc::new(provider.clone()), crate::tool::Registry::empty());
    initialize_remote_session(agent.session_id(), true).unwrap();
    todo::save_todos(agent.session_id(), &open_snapshot().todos).unwrap();
    let (tx, _rx) = mpsc::unbounded_channel();
    run(&mut agent, "start", vec![], None, tx.clone())
        .await
        .unwrap();
    assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
    let state = read_state(&state_path(agent.session_id()).unwrap()).unwrap();
    assert_eq!(state.turns, 0);
    assert!(state.last_notice.unwrap().contains("provider denied"));

    // Call two returns an ordinary tool error. The full retry budget survives.
    run(&mut agent, "work on another task", vec![], None, tx)
        .await
        .unwrap();
    assert_eq!(provider.calls.load(Ordering::SeqCst), 2 + RETRY_LIMIT);
}

#[tokio::test]
async fn interrupted_stream_skips_auto_poke_only_for_that_turn() {
    use crate::server::turn_failover::process_locked_message_with_server_failover;

    let _lock = crate::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _restore = RestoreHome(jcode_env::var_os("JCODE_HOME"));
    crate::env::set_var("JCODE_HOME", home.path());
    crate::config::Config::invalidate_cache();
    let blocked = Arc::new(tokio::sync::Notify::new());
    let provider = RecordingProvider {
        block_first_stream: Some(blocked.clone()),
        ..Default::default()
    };
    let mut agent = Agent::new_with_initial_working_dir(
        Arc::new(provider.clone()),
        crate::tool::Registry::empty(),
        home.path().to_str(),
    );
    let session = agent.session_id().to_owned();
    *provider.progress_session.lock().unwrap() = Some(session.clone());
    todo::save_todos(&session, &open_snapshot().todos).unwrap();
    initialize_remote_session(&session, true).unwrap();
    let path = state_path(&session).unwrap();
    let shutdown = agent.graceful_shutdown_signal();
    let (tx, _rx) = mpsc::unbounded_channel();

    // Fire only after the provider stream is polled, with ActiveTurnGuard live.
    let turn =
        process_locked_message_with_server_failover(&mut agent, "start", vec![], None, tx.clone());
    let interrupt = async {
        blocked.notified().await;
        shutdown.fire();
    };
    let (result, ()) = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        tokio::join!(turn, interrupt)
    })
    .await
    .expect("interrupted stream did not return");
    result.unwrap();
    assert!(
        !shutdown.is_set(),
        "the stream guard resets the shared flag"
    );
    assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
    let state = read_state(&path).unwrap();
    assert!(state.poke_enabled);
    assert_eq!(state.turns, 0);
    assert!(state.last_notice.unwrap().contains("turn was interrupted"));

    // No manual reset or /poke: a new lease can continue the same pending work.
    process_locked_message_with_server_failover(&mut agent, "resume", vec![], None, tx)
        .await
        .unwrap();
    // The resumed user turn plus the unchanged-todo retry budget.
    assert_eq!(provider.calls.load(Ordering::SeqCst), 2 + RETRY_LIMIT);
    assert!(read_state(&path).unwrap().turns > 0);
}

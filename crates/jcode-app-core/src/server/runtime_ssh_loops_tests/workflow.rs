// Purpose: Drive workflow controls, plan-only runs, failed arguments and recovery against an agent.
// Invariants: Persist per-session choices, keep status reads side-effect free and recover the actual context only once.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/runtime_ssh_loops_tests/workflow.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server/runtime_ssh_loops/commands.rs
// ├── crates/jcode-app-core/src/server/runtime_ssh_loops/followups.rs
// ├── crates/jcode-app-core/src/server/runtime_ssh_loops_tests.rs
// ├── crates/jcode-app-core/src/server/turn_failover_helpers_01.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn remote_loop_runtime_executes_turns_persists_controls_and_recovers_actual_context() {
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
    let (tx, _rx) = mpsc::unbounded_channel();
    // Ordinary sessions now delegate to the daemon without a special subscribe.
    // Disable explicitly here so the workflow assertions below start fresh.
    control(&session_id, "poke", &["off".into()])
        .unwrap()
        .unwrap();
    todo::save_todos(&session_id, &open_snapshot().todos).unwrap();
    run_followups(&mut agent, tx.clone()).await.unwrap();
    assert_eq!(provider.calls.load(Ordering::SeqCst), 0);
    assert!(state_path(&session_id).unwrap().exists());

    let (start, _) = execute(&mut agent, "improve", &["parser reliability".into()])
        .await
        .unwrap();
    assert!(
        start["next_prompt"]
            .as_str()
            .unwrap()
            .contains("parser reliability")
    );
    crate::server::turn_failover::process_locked_message_with_server_failover(
        &mut agent,
        start["next_prompt"].as_str().unwrap(),
        vec![],
        None,
        tx.clone(),
    )
    .await
    .unwrap();
    // One launch plus the bounded real follow-up turns.
    assert_eq!(provider.calls.load(Ordering::SeqCst), 1 + RETRY_LIMIT);
    run_followups(&mut agent, tx.clone()).await.unwrap();
    assert_eq!(
        provider.calls.load(Ordering::SeqCst),
        1 + RETRY_LIMIT,
        "persisted budget cannot reset at each turn"
    );

    // Busy-safe controls take only a session ID and work while Agent is locked.
    let agent_lock = tokio::sync::Mutex::new(agent);
    let mut guard = agent_lock.lock().await;
    let (status, _) = control(&session_id, "improve", &["status".into()])
        .unwrap()
        .unwrap();
    assert_eq!(status["workflow"]["focus"], "parser reliability");
    assert_eq!(status["todos"][0]["id"], "remote-task");
    control(&session_id, "improve", &["stop".into()])
        .unwrap()
        .unwrap();
    assert!(
        !read_state(&state_path(&session_id).unwrap())
            .unwrap()
            .workflow
            .unwrap()
            .active
    );
    run_followups(&mut guard, tx.clone()).await.unwrap();
    assert_eq!(provider.calls.load(Ordering::SeqCst), 1 + RETRY_LIMIT);
    let (resumed, _) = execute(&mut guard, "improve", &["resume".into()])
        .await
        .unwrap();
    assert!(
        resumed["next_prompt"]
            .as_str()
            .unwrap()
            .contains("parser reliability")
    );
    let (plan, _) = execute(
        &mut guard,
        "refactor",
        &["plan".into(), "boundaries".into()],
    )
    .await
    .unwrap();
    assert!(
        plan["next_prompt"]
            .as_str()
            .unwrap()
            .contains("Do not edit files")
    );
    run_followups(&mut guard, tx.clone()).await.unwrap();
    assert_eq!(provider.calls.load(Ordering::SeqCst), 1 + RETRY_LIMIT);
    // Stopping an unrelated workflow must not clobber the active refactor.
    control(&session_id, "improve", &["stop".into()])
        .unwrap()
        .unwrap();
    assert!(
        read_state(&state_path(&session_id).unwrap())
            .unwrap()
            .workflow
            .unwrap()
            .active
    );
    assert!(
        execute(
            &mut guard,
            "refactor",
            &["resume".into(), "unexpected".into()]
        )
        .await
        .is_err()
    );
    assert!(execute(&mut guard, "poke", &["typo".into()]).await.is_err());
    assert!(execute(&mut guard, "fix", &["wipe".into()]).await.is_err());

    // /fix performs real tool-pair repair, preserves session and history, and
    // does not ask the model to pretend to recover runtime state.
    guard.add_message(
        Role::Assistant,
        vec![ContentBlock::ToolUse {
            id: "interrupted-call".into(),
            name: "bash".into(),
            input: json!({"command": "true"}),
            thought_signature: None,
        }],
    );
    let before = guard.message_count();
    let calls_before_fix = provider.calls.load(Ordering::SeqCst);
    let (fixed, _) = execute(&mut guard, "fix", &[]).await.unwrap();
    assert_eq!(fixed["session_id"], session_id);
    assert_eq!(fixed["repaired_tool_outputs"], 1);
    assert_eq!(fixed["history_preserved"], true);
    assert!(guard.message_count() >= before);
    assert_eq!(provider.calls.load(Ordering::SeqCst), calls_before_fix);
    let (fixed_again, _) = execute(&mut guard, "fix", &[]).await.unwrap();
    assert_eq!(fixed_again["repaired_tool_outputs"], 0);

    let other = "session_other_remote";
    let (other_status, _) = control(other, "poke", &["status".into()]).unwrap().unwrap();
    assert_eq!(other_status["poke_enabled"], false);
    assert!(!state_path(other).unwrap().exists(), "status is read-only");
}

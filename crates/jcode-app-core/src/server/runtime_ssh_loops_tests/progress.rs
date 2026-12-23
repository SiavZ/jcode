// Purpose: Compare productive follow-ups with repeated turns that make no progress.
// Invariants: Bound repeated attempts for one request while allowing demonstrated progress to reset the streak.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/runtime_ssh_loops_tests/progress.rs
// ├── crates/jcode-app-core/src/agent.rs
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
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn two_tool_free_pokes_stop_only_this_request_and_a_tool_resets_the_streak() {
    use crate::server::turn_failover::process_locked_message_with_server_failover as run;
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let provider = RecordingProvider {
        // User, failed tool, no tool, no tool. Then a new user and two pokes.
        // Both streaks end inside the three-attempt budget for unchanged todos.
        tool_free_calls: &[1, 3, 4, 5, 6, 7],
        ..Default::default()
    };
    let mut agent = Agent::new(Arc::new(provider.clone()), crate::tool::Registry::empty());
    let session = agent.session_id().to_owned();
    *provider.progress_session.lock().unwrap() = Some(session.clone());
    initialize_remote_session(&session, true).unwrap();
    for (input, expected_calls, expected_pokes) in [("start", 4, 3), ("continue", 7, 5)] {
        // New todo content earns the second request fresh attempts.
        let mut todos = open_snapshot().todos;
        todos[0].content = format!("finish remote work for {input}");
        todo::save_todos(&session, &todos).unwrap();
        let (tx, mut rx) = mpsc::unbounded_channel();
        run(&mut agent, input, vec![], None, tx).await.unwrap();
        assert_eq!(provider.calls.load(Ordering::SeqCst), expected_calls);
        let state = read_state(&state_path(&session).unwrap()).unwrap();
        assert_eq!(state.turns, expected_pokes);
        assert!(state.poke_enabled);
        assert_eq!(
            state.last_notice.as_deref(),
            Some(todo::TOOL_FREE_POKE_NOTICE)
        );
        assert_eq!(todo::load_todos(&session).unwrap(), todos);
        let mut notices = 0;
        while let Ok(event) = rx.try_recv() {
            if matches!(event, ServerEvent::Notification { message, .. } if message == todo::TOOL_FREE_POKE_NOTICE)
            {
                notices += 1;
            }
        }
        assert_eq!(notices, 1);
    }
}

#[tokio::test]
async fn productive_remote_campaign_exceeds_old_turn_cap_then_stops_on_no_progress() {
    let _lock = crate::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _restore = RestoreHome(jcode_env::var_os("JCODE_HOME"));
    crate::env::set_var("JCODE_HOME", home.path());
    crate::config::Config::invalidate_cache();
    let calls = Arc::new(AtomicUsize::new(0));
    let progress_session = Arc::new(std::sync::Mutex::new(None));
    // Allocate a session first so the provider can publish durable progress
    // exactly as a model's todo tool would during each real continuation.
    let mut agent = Agent::new_with_initial_working_dir(
        Arc::new(RecordingProvider {
            calls: Arc::clone(&calls),
            progress_session: Arc::clone(&progress_session),
            progress_turns: 40,
            ..Default::default()
        }),
        crate::tool::Registry::empty(),
        home.path().to_str(),
    );
    let session_id = agent.session_id().to_string();
    *progress_session.lock().unwrap() = Some(session_id.clone());
    todo::save_todos(&session_id, &open_snapshot().todos).unwrap();
    initialize_remote_session(&session_id, true).unwrap();
    let (tx, rx) = mpsc::unbounded_channel();
    drop(rx);
    run_followups(&mut agent, tx.clone()).await.unwrap();
    let expected_turns = 40 + RETRY_LIMIT;
    assert_eq!(calls.load(Ordering::SeqCst), expected_turns);
    let state = read_state(&state_path(&session_id).unwrap()).unwrap();
    assert!(state.poke_enabled, "productive work must not disable poke");
    assert_eq!(state.turns, expected_turns as u64);
    initialize_remote_session(&session_id, true).unwrap();
    run_followups(&mut agent, tx).await.unwrap();
    assert_eq!(
        calls.load(Ordering::SeqCst),
        expected_turns,
        "no-progress budget survives reattach"
    );
}

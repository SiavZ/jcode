// Purpose: Check that a daemon stop before a headless turn saved its reminder keeps the continuation.
// Invariants: The continuation asks the model once over all daemons.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/headless_recovery_tests/daemon_stop.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/headless_recovery_tests.rs
// ├── crates/jcode-app-core/src/server/reload_recovery.rs
// ├── crates/jcode-app-core/src/tool/selfdev/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

/// A1-1: the daemon stops after it scheduled the worker's turn and before that
/// turn saved its reminder. The next daemon must still continue the work, once.
#[test]
fn daemon_stop_before_the_reminder_is_saved_keeps_the_continuation() -> Result<()> {
    let _lock = crate::storage::lock_test_env();
    let root = tempfile::TempDir::new()?;
    let _env = IsolatedEnv::new(root.path());
    let id = seed_worker("running", false, true)?;
    let reminder = "durable-headless-continuation-marker";
    reload_recovery::persist_intent(
        "reload-headless-stop",
        &id,
        reload_recovery::ReloadRecoveryRole::Headless,
        crate::tool::selfdev::ReloadRecoveryDirective {
            continuation_message: reminder.to_string(),
            ..Default::default()
        },
        "headless stop regression",
    )?;
    let provider = Arc::new(RecordingProvider::default());
    let runtime = || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
    };
    // Dropping the runtime is the stop: the scheduled turn never runs.
    let stopped = runtime()?;
    stopped.block_on(async {
        let server = Server::new(provider.clone());
        server.recover_headless_sessions_on_startup().await;
        assert!(
            server.sessions.read().await[&id].try_lock().is_err(),
            "the turn must be scheduled"
        );
    });
    drop(stopped);
    let saved = format!("{:?}", Session::load(&id)?.messages);
    assert!(!saved.contains(reminder), "the stop came too late: {saved}");
    assert_eq!(provider.calls(), 0);
    assert!(
        reload_recovery::has_pending_for_session(&id),
        "the continuation counts as delivered although nothing saved it"
    );

    runtime()?.block_on(async {
        let server = Server::new(provider.clone());
        server.recover_headless_sessions_on_startup().await;
        assert_eq!(wait_terminal(&server, &id).await, "ready");
        assert!(!reload_recovery::has_pending_for_session(&id));
        // One more daemon finds nothing left to continue.
        let server = Server::new(provider.clone());
        server.recover_headless_sessions_on_startup().await;
        assert!(server.sessions.read().await.is_empty());
        assert_eq!(provider.calls(), 1);
    });
    let requests = provider.requests.lock().unwrap();
    assert_eq!(format!("{:?}", requests[0]).matches(reminder).count(), 1);
    Ok(())
}

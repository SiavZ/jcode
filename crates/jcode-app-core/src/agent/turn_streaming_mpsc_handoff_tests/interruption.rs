// Purpose: Interrupt active work and existing waits with queued urgent input.
// Invariants: Leave input queued for injection and avoid creating a nested background task.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/turn_streaming_mpsc_handoff_tests/interruption.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/agent/tool_handoff.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc_handoff_tests.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/wait_registry.rs
// ├── crates/jcode-base/src/background.rs
// ├── external: futures [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;
// Not a paused clock: adoption waits on the shared manager's locks, held by
// parallel tests, and a paused clock would jump to the timeouts meanwhile.
#[tokio::test]
async fn asap_hands_off_live_work_and_leaves_input_for_injection() {
    let session = "asap-handoff-live";
    let queue = SoftInterruptQueue::default();
    let registry = Registry::empty();
    let release = Arc::new(tokio::sync::Notify::new());
    let probe = GatedProbe(Arc::clone(&release));
    registry.register("bg".into(), Arc::new(probe)).await;
    let ctx = ToolContext {
        session_id: session.into(),
        message_id: "message".into(),
        tool_call_id: "live-probe".into(),
        working_dir: None,
        stdin_request_tx: None,
        graceful_shutdown_signal: None,
        execution_mode: ToolExecutionMode::Direct,
    };
    let work = execute_with_background_budget(
        registry,
        "bg".into(),
        serde_json::json!({"action":"status"}),
        ctx,
        queue.clone(),
        Duration::ZERO,
    );
    tokio::pin!(work);
    assert!(futures::poll!(&mut work).is_pending());
    tokio::time::sleep(Duration::from_millis(10)).await;
    queue
        .lock()
        .unwrap()
        .push(interleave(SoftInterruptSource::BackgroundTask));
    crate::wait_registry::notify_user_input(session);
    assert!(futures::poll!(&mut work).is_pending());
    queue
        .lock()
        .unwrap()
        .push(interleave(SoftInterruptSource::User));
    crate::wait_registry::notify_user_input(session);
    let result = tokio::time::timeout(Duration::from_secs(10), work)
        .await
        .unwrap()
        .unwrap();
    assert!(result.output.contains(PROMPT_REASON));
    assert_eq!(queue.lock().unwrap().len(), 2);
    let id = result
        .output
        .split_once("task_id: ")
        .unwrap()
        .1
        .split_once(')')
        .unwrap()
        .0;
    release.notify_one();
    let bg = crate::background::global();
    bg.wait(id, Duration::from_secs(10), false).await.unwrap();
    assert_eq!(bg.output(id).await.unwrap(), "wait finished");
}

#[tokio::test(start_paused = true)]
async fn asap_already_queued_releases_wait_without_nesting_a_task() {
    let registry = Registry::empty();
    registry.register("bg".into(), Arc::new(WaitProbe)).await;
    let queue = SoftInterruptQueue::default();
    queue
        .lock()
        .unwrap()
        .push(interleave(SoftInterruptSource::User));
    let ctx = ToolContext {
        session_id: "asap-wait".into(),
        message_id: "message".into(),
        tool_call_id: "wait-probe".into(),
        working_dir: None,
        stdin_request_tx: None,
        graceful_shutdown_signal: None,
        execution_mode: ToolExecutionMode::Direct,
    };
    let result = execute_with_background(
        registry,
        "bg".into(),
        serde_json::json!({"action":"wait"}),
        ctx,
        queue,
    )
    .await
    .unwrap();
    assert!(result.output.contains("Wait ended"));
    assert!(!result.output.contains("task_id:"));
}

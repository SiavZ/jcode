// Purpose: Verify SDK receipt gating and callback handoff budgets.
// Invariants: Keep dispatched work attached until receipt and respect disabled automatic handoff.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/turn_streaming_mpsc_handoff_tests/dispatch.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/agent/tool_handoff.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc_handoff_tests.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/tool/remote_exec.rs
// ├── crates/jcode-app-core/src/tool/sdk.rs
// ├── crates/jcode-app-core/src/wait_registry.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── external: futures [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;
#[tokio::test(start_paused = true)]
async fn sdk_dispatch_cannot_be_backgrounded_before_its_receipt() {
    use crate::protocol::{SessionToolConfig, SessionToolDefinition};
    use crate::tool::{remote_exec::UnknownToolOutcome, sdk};
    let session = "callback-receipt-budget";
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    sdk::configure(
        session,
        session,
        SessionToolConfig {
            custom: vec![SessionToolDefinition {
                name: "bg".into(),
                description: "sdk override".into(),
                parameters: serde_json::json!({}),
            }],
            ..Default::default()
        },
        tx,
    )
    .unwrap();
    assert!(requires_receipt(session, "functions.bg"));
    for tool in ["functions.file_write", "Bash", "batch", "codemode"] {
        assert!(requires_receipt("tenant::child", tool));
    }
    let ctx = ToolContext {
        session_id: session.into(),
        message_id: "message".into(),
        tool_call_id: "sdk-budget".into(),
        working_dir: None,
        stdin_request_tx: None,
        graceful_shutdown_signal: None,
        execution_mode: ToolExecutionMode::AgentTurn,
    };
    for action in ["status", "wait"] {
        let queue = SoftInterruptQueue::default();
        let work = execute_with_background_budget(
            Registry::empty(),
            "functions.bg".into(),
            serde_json::json!({"action":action}),
            ctx.clone(),
            queue.clone(),
            Duration::from_millis(1),
        );
        tokio::pin!(work);
        let event = tokio::select! {
            result = &mut work => panic!("unexpected early handoff: {result:?}"),
            event = rx.recv() => event.unwrap(),
        };
        let ServerEvent::ToolCall { call_id, .. } = event else {
            panic!()
        };
        queue
            .lock()
            .unwrap()
            .push(interleave(SoftInterruptSource::User));
        crate::wait_registry::notify_user_input(session);
        tokio::time::advance(Duration::from_secs(2)).await;
        assert!(futures::poll!(&mut work).is_pending());
        if action == "status" {
            sdk::complete(session, session, &call_id, "settled".into(), None).unwrap();
            assert_eq!(work.await.unwrap().output, "settled");
        } else {
            drop(sdk::ConnectionGuard(session.into()));
            assert!(work.await.unwrap_err().is::<UnknownToolOutcome>());
        }
    }
    sdk::remove_session(session);
}

#[tokio::test(start_paused = true)]
async fn callback_paths_honor_custom_and_disabled_budgets() {
    // SDK and nonstreaming calls share execute_with_background_budget.
    for (budget, action, backgrounded) in [
        (Duration::from_millis(1250), "status", true),
        (Duration::from_secs(12), "status", false),
        (Duration::ZERO, "status", false),
        (Duration::from_millis(10), "wait", false),
    ] {
        let registry = Registry::empty();
        // Adoption can wait on the shared manager's lock, held by a parallel
        // test; a paused clock would jump to a probe timer meanwhile.
        let release = Arc::new(tokio::sync::Notify::new());
        if backgrounded {
            let probe = GatedProbe(Arc::clone(&release));
            registry.register("bg".into(), Arc::new(probe)).await;
        } else {
            registry.register("bg".into(), Arc::new(WaitProbe)).await;
        }
        let ctx = ToolContext {
            session_id: format!("configured-handoff-{action}-{}", budget.as_millis()),
            message_id: "message".into(),
            tool_call_id: "configured-probe".into(),
            working_dir: None,
            stdin_request_tx: None,
            graceful_shutdown_signal: None,
            execution_mode: ToolExecutionMode::Direct,
        };
        let start = tokio::time::Instant::now();
        let result = execute_with_background_budget(
            registry,
            "bg".into(),
            serde_json::json!({"action": action, "intent": "Run  parser\ntests"}),
            ctx,
            Default::default(),
            budget,
        )
        .await
        .unwrap();
        if backgrounded {
            assert_eq!(start.elapsed(), budget);
            release.notify_one();
            assert!(result.output.contains("automatically after 1.25 seconds"));
            assert!(result.output.contains("task_id:"));
            let task_id = result
                .output
                .split("task_id: ")
                .nth(1)
                .unwrap()
                .split(')')
                .next()
                .unwrap();
            let finished = crate::background::global()
                .wait(task_id, Duration::from_secs(30), false)
                .await
                .unwrap();
            assert_eq!(
                finished.task.status,
                crate::bus::BackgroundTaskStatus::Completed
            );
            // The intent names the task, so waits do not read "Waiting for bg".
            assert_eq!(
                finished.task.display_name.as_deref(),
                Some("Run parser tests")
            );
            assert_eq!(
                crate::background::global().output(task_id).await.unwrap(),
                "wait finished"
            );
        } else {
            assert_eq!(start.elapsed(), Duration::from_secs(8));
            assert_eq!(result.output, "wait finished");
        }
    }
}

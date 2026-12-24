// Purpose: Exercise timed, manual and shutdown handoffs with gated tools and shell probes.
// Invariants: Keep user decisions and background waits attached and preserve each call's delivery flags.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/turn_streaming_mpsc_handoff_tests.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/agent/handoff_deadline_cleanup_tests.rs
// ├── crates/jcode-app-core/src/agent/tool_handoff.rs
// ├── crates/jcode-app-core/src/agent/tool_handoff_contract_tests.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc_handoff_tests/dispatch.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc_handoff_tests/interruption.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/bus.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

#[cfg(unix)]
#[path = "handoff_deadline_cleanup_tests.rs"]
mod deadline_cleanup;

#[tokio::test(start_paused = true)]
async fn configured_streaming_budget_and_disabled_handoff() {
    for budget in [Duration::from_millis(25), Duration::from_secs(12)] {
        let bg = InterruptSignal::new();
        let shutdown = InterruptSignal::new();
        let owner = crate::background::ToolHandoff::default();
        let start = tokio::time::Instant::now();
        assert!(wait_for_tool_handoff(&bg, &shutdown, &owner, true, budget).await);
        assert_eq!(start.elapsed(), budget);
    }
    for shutdown_requested in [false, true] {
        let bg = InterruptSignal::new();
        let shutdown = InterruptSignal::new();
        let owner = crate::background::ToolHandoff::default();
        tokio::select! {
            biased;
            _ = wait_for_tool_handoff(&bg, &shutdown, &owner, true, Duration::ZERO) => {
                panic!("zero budget should disable automatic handoff");
            }
            _ = tokio::time::sleep(Duration::from_secs(30)) => {}
        }
        if shutdown_requested {
            shutdown.fire();
        } else {
            bg.fire();
        }
        assert!(!wait_for_tool_handoff(&bg, &shutdown, &owner, true, Duration::ZERO).await);
    }
}

#[path = "turn_streaming_mpsc_handoff_tests/dispatch.rs"]
mod dispatch;
struct WaitProbe;

/// A [`WaitProbe`] that finishes when released instead of on a timer.
struct GatedProbe(Arc<tokio::sync::Notify>);

#[async_trait::async_trait]
impl crate::tool::Tool for GatedProbe {
    fn name(&self) -> &str {
        "bg"
    }
    fn description(&self) -> &str {
        "Gated wait probe"
    }
    fn parameters_schema(&self) -> serde_json::Value {
        serde_json::json!({"type":"object"})
    }
    async fn execute(
        &self,
        _: serde_json::Value,
        _: ToolContext,
    ) -> Result<crate::tool::ToolOutput> {
        self.0.notified().await;
        Ok(crate::tool::ToolOutput::new("wait finished"))
    }
}

#[tokio::test(start_paused = true)]
async fn ask_user_waits_past_budget_and_returns_its_answer() {
    let registry = Registry::empty();
    registry
        .register("ask_user".into(), Arc::new(WaitProbe))
        .await;
    let ctx = ToolContext {
        session_id: "foreground-ask-user-probe".into(),
        message_id: "message".into(),
        tool_call_id: "ask-user-probe".into(),
        working_dir: None,
        stdin_request_tx: None,
        graceful_shutdown_signal: None,
        execution_mode: ToolExecutionMode::Direct,
    };
    let start = tokio::time::Instant::now();
    let result = execute_with_background_budget(
        registry,
        "ask_user".into(),
        serde_json::json!({"question": "Continue?"}),
        ctx,
        Arc::new(std::sync::Mutex::new(vec![interleave(
            SoftInterruptSource::User,
        )])),
        Duration::from_secs(3),
    )
    .await
    .unwrap();
    assert_eq!(start.elapsed(), Duration::from_secs(8));
    assert_eq!(result.output, "wait finished");
}

#[tokio::test(start_paused = true)]
async fn streaming_ask_user_wait_is_not_automatically_backgrounded() {
    for input in [
        serde_json::json!({}),
        serde_json::json!({"action": "choose"}),
    ] {
        assert!(!auto_background_allowed("ask_user", &input));
        let bg = InterruptSignal::new();
        let shutdown = InterruptSignal::new();
        let owner = crate::background::ToolHandoff::default();
        tokio::select! {
            biased;
            _ = wait_for_tool_handoff(&bg, &shutdown, &owner, auto_background_allowed("ask_user", &input), Duration::from_secs(3)) => {
                panic!("human decision was automatically backgrounded");
            }
            _ = tokio::time::sleep(Duration::from_secs(30)) => {}
        }
        shutdown.fire();
        assert!(
            !wait_for_tool_handoff(&bg, &shutdown, &owner, false, Duration::from_secs(3)).await
        );
    }
}

#[async_trait::async_trait]
impl crate::tool::Tool for WaitProbe {
    fn name(&self) -> &str {
        "bg"
    }
    fn description(&self) -> &str {
        "Wait probe"
    }
    fn parameters_schema(&self) -> serde_json::Value {
        serde_json::json!({"type":"object"})
    }
    async fn execute(
        &self,
        _: serde_json::Value,
        _: ToolContext,
    ) -> Result<crate::tool::ToolOutput> {
        tokio::time::sleep(Duration::from_secs(8)).await;
        Ok(crate::tool::ToolOutput::new("wait finished"))
    }
}

#[tokio::test(start_paused = true)]
async fn nonstreaming_background_wait_returns_original_result_after_budget() {
    let registry = Registry::empty();
    registry.register("bg".into(), Arc::new(WaitProbe)).await;
    let ctx = ToolContext {
        session_id: "foreground-wait-probe".into(),
        message_id: "message".into(),
        tool_call_id: "wait-probe".into(),
        working_dir: None,
        stdin_request_tx: None,
        graceful_shutdown_signal: None,
        execution_mode: ToolExecutionMode::Direct,
    };
    let start = tokio::time::Instant::now();
    let result = execute_with_background(
        registry,
        "bg".into(),
        serde_json::json!({"action":"wait"}),
        ctx,
        Default::default(),
    )
    .await
    .unwrap();
    assert_eq!(result.output, "wait finished");
    assert_eq!(start.elapsed(), Duration::from_secs(8));
}

#[tokio::test(start_paused = true)]
async fn background_wait_is_not_automatically_backgrounded() {
    let input = serde_json::json!({"action": "wait", "task_id": "task"});
    assert!(!auto_background_allowed("bg", &input));
    assert!(auto_background_allowed(
        "bg",
        &serde_json::json!({"action": "status"})
    ));
    assert!(auto_background_allowed("bash", &input));
    let bg = InterruptSignal::new();
    let shutdown = InterruptSignal::new();
    let owner = crate::background::ToolHandoff::default();
    tokio::select! {
        biased;
        _ = wait_for_tool_handoff(&bg, &shutdown, &owner, auto_background_allowed("bg", &input), Duration::from_secs(3)) => {
            panic!("bg wait was backgrounded while waiting for its dependency");
        }
        _ = tokio::time::sleep(Duration::from_secs(30)) => {}
    }
    // Reloads still interrupt a wait safely, without waiting for its deadline.
    shutdown.fire();
    assert!(!wait_for_tool_handoff(&bg, &shutdown, &owner, false, Duration::from_secs(3)).await);
}

#[tokio::test(start_paused = true)]
async fn slow_tool_handoff_occurs_after_three_seconds_without_cancelling_work() {
    let bg = InterruptSignal::new();
    let shutdown = InterruptSignal::new();
    let owner = crate::background::ToolHandoff::default();
    let mut work = tokio::spawn(async {
        tokio::time::sleep(Duration::from_secs(10)).await;
        42
    });
    let start = tokio::time::Instant::now();
    tokio::select! {
        biased;
        _ = &mut work => panic!("slow work completed before handoff"),
        automatic = wait_for_tool_handoff(&bg, &shutdown, &owner, true, Duration::from_secs(3)) => assert!(automatic),
    }
    assert_eq!(start.elapsed(), Duration::from_secs(3));
    assert!(!work.is_finished());
    assert_eq!(work.await.unwrap(), 42);
}

#[tokio::test(start_paused = true)]
async fn fast_tool_finishes_in_foreground() {
    let bg = InterruptSignal::new();
    let shutdown = InterruptSignal::new();
    let owner = crate::background::ToolHandoff::default();
    tokio::select! {
        biased;
        _ = tokio::time::sleep(Duration::from_secs(1)) => {},
        _ = wait_for_tool_handoff(&bg, &shutdown, &owner, true, Duration::from_secs(3)) => panic!("fast tool backgrounded"),
    }
}

#[tokio::test(start_paused = true)]
async fn manual_background_and_shutdown_do_not_wait_for_budget() {
    for shutdown_requested in [false, true] {
        let bg = InterruptSignal::new();
        let shutdown = InterruptSignal::new();
        let owner = crate::background::ToolHandoff::default();
        if shutdown_requested {
            shutdown.fire();
        } else {
            bg.fire();
        }
        let start = tokio::time::Instant::now();
        assert!(!wait_for_tool_handoff(&bg, &shutdown, &owner, true, Duration::from_secs(3)).await);
        assert_eq!(start.elapsed(), Duration::ZERO);
    }
}

#[tokio::test(start_paused = true)]
async fn handoff_keeps_the_calls_own_delivery_flags() {
    let registry = Registry::empty();
    registry.register("bash".into(), Arc::new(WaitProbe)).await;
    let ctx = ToolContext {
        session_id: "handoff-delivery-flags".into(),
        message_id: "message".into(),
        tool_call_id: "delivery-probe".into(),
        working_dir: None,
        stdin_request_tx: None,
        graceful_shutdown_signal: None,
        execution_mode: ToolExecutionMode::Direct,
    };
    let result = execute_with_background_budget(
        registry,
        "bash".into(),
        serde_json::json!({"command": "true", "wake": false}),
        ctx,
        Default::default(),
        Duration::from_millis(10),
    )
    .await
    .unwrap();
    assert!(result.output.contains("You will not be notified"));
    let task_id = result.output.split("task_id: ").nth(1).unwrap();
    let task_id = task_id.split(')').next().unwrap();
    let status = crate::background::global().status(task_id).await.unwrap();
    assert!(status.notify);
    assert!(!status.wake, "explicit wake:false survives the handoff");
    assert_eq!(
        handoff_delivery("handoff-test", "bash", &serde_json::json!({})),
        (true, true)
    );
    assert_eq!(
        handoff_delivery(
            "handoff-test",
            "remote_exec",
            &serde_json::json!({"notify": false, "wake": null})
        ),
        (false, false)
    );
    // communicate's `wake` targets another agent, not this task's delivery.
    assert_eq!(
        handoff_delivery(
            "handoff-test",
            "communicate",
            &serde_json::json!({"notify": false, "wake": false})
        ),
        (true, true)
    );
}

/// Exits nonzero after the handoff budget, reporting it as bash does.
struct FailingShellProbe;

#[async_trait::async_trait]
impl crate::tool::Tool for FailingShellProbe {
    fn name(&self) -> &str {
        "bash"
    }
    fn description(&self) -> &str {
        "Failing shell probe"
    }
    fn parameters_schema(&self) -> serde_json::Value {
        serde_json::json!({"type":"object"})
    }
    async fn execute(
        &self,
        _: serde_json::Value,
        _: ToolContext,
    ) -> Result<crate::tool::ToolOutput> {
        tokio::time::sleep(Duration::from_millis(200)).await;
        Ok(crate::tool::ToolOutput::new("exit 7")
            .with_metadata(serde_json::json!({"exit_code": 7})))
    }
}

/// A shell called by an alias (`shell`, `functions.bash`) that exits nonzero
/// after its handoff is a failed task, as it is when called as `bash`.
#[tokio::test]
async fn handed_off_shell_alias_records_a_nonzero_exit_as_failed() {
    for alias in ["shell", "shell_exec", "functions.bash"] {
        let registry = Registry::empty();
        registry
            .register("bash".into(), Arc::new(FailingShellProbe))
            .await;
        let ctx = ToolContext {
            session_id: format!("handoff-alias-{alias}"),
            message_id: "message".into(),
            tool_call_id: "alias-probe".into(),
            working_dir: None,
            stdin_request_tx: None,
            graceful_shutdown_signal: None,
            execution_mode: ToolExecutionMode::Direct,
        };
        let result = execute_with_background_budget(
            registry,
            alias.into(),
            serde_json::json!({"command": "exit 7"}),
            ctx,
            Default::default(),
            Duration::from_millis(10),
        )
        .await
        .unwrap();
        let task_id = result.output.split("task_id: ").nth(1).unwrap();
        let task_id = task_id.split(')').next().unwrap();
        let finished = crate::background::global()
            .wait(task_id, Duration::from_secs(10), false)
            .await
            .expect("adopted task should exist");
        assert_eq!(
            finished.task.status,
            crate::bus::BackgroundTaskStatus::Failed,
            "{alias}"
        );
        assert_eq!(finished.task.exit_code, Some(7), "{alias}");
    }
}

#[cfg(unix)]
#[path = "tool_handoff_contract_tests.rs"]
mod contracts;

fn interleave(source: SoftInterruptSource) -> SoftInterruptMessage {
    SoftInterruptMessage {
        content: "respond now".into(),
        images: vec![],
        urgent: false,
        source,
        client_id: Some("asap-1".into()),
    }
}

#[path = "turn_streaming_mpsc_handoff_tests/interruption.rs"]
mod interruption;

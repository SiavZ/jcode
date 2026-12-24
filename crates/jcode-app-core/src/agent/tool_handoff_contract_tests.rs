// Purpose: Exercise shell aliases, explicit timeouts, cancellation and persisted reload handoffs.
// Invariants: Terminate cancelled processes and preserve exit status and delivery semantics for handed-off work.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/tool_handoff_contract_tests.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/agent/handoff_live_output_tests.rs
// ├── crates/jcode-app-core/src/agent/tool_handoff.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc_handoff_tests.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/tool/sdk.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/platform.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: libc [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;
#[test]
fn custom_sdk_shell_names_keep_default_completion_delivery() {
    let _env = crate::storage::lock_test_env();
    struct Cleanup(String);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            crate::tool::sdk::remove_session(&self.0);
        }
    }
    for (index, (custom, called)) in [
        ("shell", "shell"),
        ("Bash", "functions.Bash"),
        ("bash", "shell"),
        ("bash", "functions.bash"),
        ("remote_exec", "remote_exec"),
    ]
    .into_iter()
    .enumerate()
    {
        let session = format!("sdk-handoff-delivery-{index}");
        let _cleanup = Cleanup(session.clone());
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        crate::tool::sdk::configure(
            &session,
            "handoff-owner",
            crate::protocol::SessionToolConfig {
                custom: vec![crate::protocol::SessionToolDefinition {
                    name: custom.into(),
                    description: "Custom SDK callback".into(),
                    parameters: serde_json::json!({"type":"object"}),
                }],
                ..Default::default()
            },
            tx,
        )
        .unwrap();
        // A callback keeps its call until the SDK client answers, so only the
        // decision can be checked here, not a finished handoff.
        assert!(requires_receipt(&session, called));
        assert_eq!(
            handoff_delivery(
                &session,
                called,
                &serde_json::json!({"notify":false,"wake":false})
            ),
            (true, true),
            "{called} overrides {custom}"
        );
    }
}

#[tokio::test]
async fn cancelling_outer_owned_detached_bash_stops_the_actual_command() {
    let _env = crate::storage::lock_test_env();
    check_cancelled_shell(true).await;
}

#[tokio::test]
async fn cancelling_outer_owned_piped_bash_stops_the_actual_command() {
    let _env = crate::storage::lock_test_env();
    check_cancelled_shell(false).await;
}

async fn check_cancelled_shell(detached: bool) {
    let directory = tempfile::tempdir().unwrap();
    let started = directory.path().join("started");
    let release = directory.path().join("release");
    let changed = directory.path().join("changed-after-cancel");
    let session = format!(
        "cancel-detached-{}",
        directory.path().file_name().unwrap().to_string_lossy()
    );
    let registry = Registry::new(Arc::new(NoRequestProvider)).await;
    let ctx = ToolContext {
        session_id: session.clone(),
        message_id: "message".into(),
        tool_call_id: "cancel-detached".into(),
        working_dir: None,
        stdin_request_tx: None,
        graceful_shutdown_signal: detached.then(InterruptSignal::new),
        execution_mode: if detached {
            ToolExecutionMode::AgentTurn
        } else {
            ToolExecutionMode::Direct
        },
    };
    let output = execute_with_background_budget(registry, "bash".into(), serde_json::json!({
        "command": format!("printf '%s' \"$$\" > '{}'; while [ ! -f '{}' ]; do sleep 0.02; done; printf late > '{}'",
            started.display(), release.display(), changed.display()),
        "timeout": 80,
    }), ctx, Default::default(), Duration::from_millis(20)).await.unwrap();
    let id = output
        .output
        .split("task_id: ")
        .nth(1)
        .unwrap()
        .split(')')
        .next()
        .unwrap();
    tokio::time::timeout(Duration::from_secs(3), async {
        while !started.exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("detached shell reaches its real command");
    let pid: u32 = std::fs::read_to_string(&started).unwrap().parse().unwrap();
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(
        crate::background::global()
            .list()
            .await
            .iter()
            .filter(|task| task.session_id == session)
            .count(),
        1
    );
    assert!(crate::background::global().cancel(id).await.unwrap());
    let stopped = tokio::time::timeout(Duration::from_secs(2), async {
        while crate::platform::is_process_running(pid) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .is_ok();
    // Always stop the owned fixture when exercising the original broken code.
    if !stopped {
        // SAFETY: kill takes no pointers; pid is this test's own fixture child.
        let _ = unsafe { libc::kill(pid as i32, libc::SIGKILL) };
        let _ = crate::platform::try_reap_child_process(pid);
    }
    std::fs::write(&release, "ready").unwrap();
    assert!(
        stopped,
        "bg cancel returned while its shell was still running"
    );
    assert!(
        !changed.exists(),
        "a cancelled command must not keep changing files"
    );
    assert_eq!(
        crate::background::global().status(id).await.unwrap().status,
        crate::bus::BackgroundTaskStatus::Failed
    );
}

#[tokio::test]
async fn explicit_shell_timeout_hands_off_with_zero_outer_budget() {
    let _env = crate::storage::lock_test_env();
    check_explicit_timeout("bash", false).await;
}

#[tokio::test]
async fn explicit_detached_timeout_hands_off_with_zero_outer_budget() {
    let _env = crate::storage::lock_test_env();
    check_explicit_timeout("bash", true).await;
}

#[tokio::test]
async fn nested_batch_shell_timeout_keeps_its_outer_call_in_the_foreground() {
    let _env = crate::storage::lock_test_env();
    check_explicit_timeout("batch", false).await;
}

async fn check_explicit_timeout(name: &str, detached: bool) {
    let directory = tempfile::tempdir().unwrap();
    let release = directory.path().join("release");
    let session = format!(
        "explicit-timeout-{name}-{}",
        directory.path().file_name().unwrap().to_string_lossy()
    );
    let registry = Registry::new(Arc::new(NoRequestProvider)).await;
    let ctx = ToolContext {
        session_id: session.clone(),
        message_id: "message".into(),
        tool_call_id: "explicit-timeout".into(),
        working_dir: None,
        stdin_request_tx: None,
        graceful_shutdown_signal: detached.then(InterruptSignal::new),
        execution_mode: if detached {
            ToolExecutionMode::AgentTurn
        } else {
            ToolExecutionMode::Direct
        },
    };
    let shell = serde_json::json!({
        "command": format!("while [ ! -f '{}' ]; do sleep 0.02; done; printf explicit-timeout-result", release.display()),
        "timeout": 20,
    });
    let input = match name {
        "batch" => serde_json::json!({"tool_calls":[{"tool":"bash","parameters":shell}]}),
        "codemode" => serde_json::json!({"code":format!("return await tools.bash({shell});")}),
        _ => shell,
    };
    let call = execute_with_background_budget(
        registry,
        name.into(),
        input,
        ctx,
        Default::default(),
        Duration::ZERO,
    );
    tokio::pin!(call);
    let handoff = tokio::time::timeout(Duration::from_secs(2), &mut call).await;
    // Release the subprocess even when the old executor ignores its deadline.
    tokio::fs::write(&release, "ready").await.unwrap();
    if name == "batch" {
        // `requires_receipt`: the caller must not end a batch before its result.
        assert!(handoff.is_err(), "a batch was handed off: {handoff:?}");
        let output = tokio::time::timeout(Duration::from_secs(10), &mut call)
            .await
            .expect("the batch must end with its shell")
            .unwrap()
            .output;
        assert!(output.contains("explicit-timeout-result"), "{output}");
        assert!(
            crate::background::global()
                .list()
                .await
                .iter()
                .all(|task| task.session_id != session)
        );
        return;
    }
    if handoff.is_err() {
        let _ = (&mut call).await;
    }
    let output = handoff
        .expect("explicit shell deadline ignored when outer budget is zero")
        .unwrap()
        .output;
    let id = output
        .split("task_id: ")
        .nth(1)
        .expect("outer executor owns the timeout handoff")
        .split(')')
        .next()
        .unwrap();
    let done = crate::background::global()
        .wait(id, Duration::from_secs(10), false)
        .await
        .unwrap();
    assert_eq!(
        done.task.status,
        crate::bus::BackgroundTaskStatus::Completed
    );
    assert!(
        crate::background::global()
            .output(id)
            .await
            .unwrap()
            .contains("explicit-timeout-result")
    );
    assert_eq!(
        crate::background::global()
            .list()
            .await
            .iter()
            .filter(|task| task.session_id == session)
            .count(),
        1
    );
}

#[tokio::test]
async fn handed_off_shell_preserves_exit_status_for_aliases_and_both_shell_paths() {
    let _env = crate::storage::lock_test_env();
    for (name, detached, code) in [
        ("bash", false, Some(7)),
        ("functions.shell", false, Some(23)),
        ("shell_exec", true, Some(9)),
        ("functions.bash", true, Some(0)),
        ("bash", false, None),
    ] {
        let project = tempfile::tempdir().unwrap();
        let release = project.path().join("release");
        let registry = Registry::new(Arc::new(NoRequestProvider)).await;
        let session = format!(
            "handoff-exit-{}-{code:?}",
            project.path().file_name().unwrap().to_string_lossy()
        );
        let ctx = ToolContext {
            session_id: session,
            message_id: "message".into(),
            tool_call_id: "shell-exit".into(),
            working_dir: Some(project.path().to_owned()),
            stdin_request_tx: None,
            graceful_shutdown_signal: detached.then(InterruptSignal::new),
            execution_mode: if detached {
                ToolExecutionMode::AgentTurn
            } else {
                ToolExecutionMode::Direct
            },
        };
        let termination = match code {
            Some(code) => format!("exit {code}"),
            None => "kill -TERM $$".to_string(),
        };
        let output = execute_with_background_budget(
            registry,
            name.into(),
            serde_json::json!({"command":format!("while [ ! -f '{}' ]; do sleep 0.02; done; printf shell-result; {termination}", release.display()),"timeout":80}),
            ctx,
            Default::default(),
            Duration::from_millis(20),
        ).await.unwrap();
        let id = output
            .output
            .split("task_id: ")
            .nth(1)
            .unwrap()
            .split(')')
            .next()
            .unwrap();
        tokio::fs::write(&release, "go").await.unwrap();
        let finished = crate::background::global()
            .wait(id, Duration::from_secs(10), false)
            .await
            .unwrap();
        let expected = if code == Some(0) {
            crate::bus::BackgroundTaskStatus::Completed
        } else {
            crate::bus::BackgroundTaskStatus::Failed
        };
        assert_eq!(
            finished.task.status, expected,
            "{name}, detached={detached}"
        );
        assert_eq!(finished.task.exit_code, code, "{name}, detached={detached}");
        assert!(
            crate::background::global()
                .output(id)
                .await
                .unwrap()
                .contains("shell-result")
        );
    }
}

#[tokio::test]
async fn outer_owned_detached_bash_survives_its_persisted_reload_handoff() {
    let _env = crate::storage::lock_test_env();
    let directory = tempfile::tempdir().unwrap();
    let started = directory.path().join("started");
    let release = directory.path().join("release");
    let signal = InterruptSignal::new();
    let ctx = ToolContext {
        session_id: format!(
            "reload-detached-{}",
            directory.path().file_name().unwrap().to_string_lossy()
        ),
        message_id: "message".into(),
        tool_call_id: "reload-detached".into(),
        working_dir: None,
        stdin_request_tx: None,
        graceful_shutdown_signal: Some(signal.clone()),
        execution_mode: ToolExecutionMode::AgentTurn,
    };
    let registry = Registry::new(Arc::new(NoRequestProvider)).await;
    let owner = Arc::new(crate::background::ToolHandoff::default());
    let call = owner.scope(registry.execute("bash", serde_json::json!({
        "command": format!("printf started > '{}'; while [ ! -f '{}' ]; do sleep 0.02; done; printf survived-reload", started.display(), release.display()),
        "timeout": 80,
    }), ctx));
    tokio::pin!(call);
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            tokio::select! {
                result = &mut call => panic!("shell exited before reload: {result:?}"),
                _ = tokio::time::sleep(Duration::from_millis(10)) => if started.exists() { break; },
            }
        }
    })
    .await
    .unwrap();
    signal.fire();
    let result = tokio::time::timeout(Duration::from_secs(3), call)
        .await
        .unwrap()
        .unwrap();
    let metadata = result.metadata.unwrap();
    assert_eq!(metadata["reload_persisted"], true);
    let id = metadata["task_id"].as_str().unwrap();
    std::fs::write(&release, "ready").unwrap();
    let done = crate::background::global()
        .wait(id, Duration::from_secs(5), false)
        .await
        .unwrap();
    assert_eq!(
        done.task.status,
        crate::bus::BackgroundTaskStatus::Completed
    );
    assert!(
        crate::background::global()
            .output(id)
            .await
            .unwrap()
            .contains("survived-reload")
    );
}

struct NoRequestProvider;

#[async_trait::async_trait]
impl Provider for NoRequestProvider {
    async fn complete(
        &self,
        _: &[Message],
        _: &[crate::message::ToolDefinition],
        _: &str,
        _: Option<&str>,
    ) -> Result<crate::provider::EventStream> {
        anyhow::bail!("shell handoff must not send a provider request")
    }

    fn name(&self) -> &str {
        "shell-test"
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(Self)
    }
}

#[path = "handoff_live_output_tests.rs"]
mod live_output;

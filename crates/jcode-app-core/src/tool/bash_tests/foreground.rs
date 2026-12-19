// Purpose: Check foreground bash output, non-interactive stdin, timeout promotion and reload persistence.
// Invariants: Commands see stdin EOF without raising input requests, and timed-out or reload-interrupted commands continue in background to completion.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/bash_tests/foreground.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/tool/bash.rs
// ├── crates/jcode-app-core/src/tool/bash_tests.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-background-types/src/lib.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn test_basic_command_no_stdin() {
    let _env = crate::storage::lock_test_env();
    let tool = BashTool::new();
    let input = json!({"command": "echo hello"});
    let ctx = make_ctx(None);
    let result = tool.execute(input, ctx).await.unwrap();
    assert!(result.output.contains("hello"));
}

#[tokio::test]
async fn test_basic_command_with_unused_stdin_channel() {
    let _env = crate::storage::lock_test_env();
    let (tx, _rx) = mpsc::unbounded_channel();
    let tool = BashTool::new();
    let input = json!({"command": "echo world"});
    let ctx = make_ctx(Some(tx));
    let result = tool.execute(input, ctx).await.unwrap();
    assert!(result.output.contains("world"));
}

#[tokio::test]
async fn test_stdin_reader_gets_eof_immediately() {
    let _env = crate::storage::lock_test_env();
    let (tx, mut rx) = mpsc::unbounded_channel::<ClientInputRequest>();
    let tool = BashTool::new();

    // Commands are non-interactive: a stdin reader sees EOF right away, and no
    // input request is ever raised.
    let input =
        json!({"command": "if read -r line; then echo got; else echo eof_ok; fi", "timeout": 5000});
    let ctx = make_ctx(Some(tx));
    let started = std::time::Instant::now();
    let result = tool.execute(input, ctx).await.unwrap();
    assert!(result.output.contains("eof_ok"), "{}", result.output);
    assert!(started.elapsed() < std::time::Duration::from_secs(2));
    assert!(rx.try_recv().is_err(), "no stdin request should be raised");
}

#[cfg(unix)]
#[tokio::test]
async fn test_command_has_no_controlling_tty_and_no_prompt_env() {
    let _env = crate::storage::lock_test_env();
    let tool = BashTool::new();
    let input = json!({
        "command": "(exec 3</dev/tty) 2>/dev/null && echo has_tty || echo no_tty; echo GTP=$GIT_TERMINAL_PROMPT",
        "timeout": 5000
    });
    let result = tool.execute(input, make_ctx(None)).await.unwrap();
    assert!(result.output.contains("no_tty"), "{}", result.output);
    assert!(result.output.contains("GTP=0"), "{}", result.output);
}

#[tokio::test]
async fn test_stdin_not_triggered_for_non_blocking_command() {
    let _env = crate::storage::lock_test_env();
    let (tx, mut rx) = mpsc::unbounded_channel::<ClientInputRequest>();
    let tool = BashTool::new();

    // This command doesn't read stdin at all
    let input = json!({"command": "echo no_stdin_needed", "timeout": 5000});
    let ctx = make_ctx(Some(tx));

    let result = tool.execute(input, ctx).await.unwrap();
    assert!(result.output.contains("no_stdin_needed"));

    // No stdin request should have been sent
    assert!(
        rx.try_recv().is_err(),
        "no stdin request should be sent for a command that doesn't read stdin"
    );
}

#[tokio::test]
async fn test_command_timeout_with_stdin_channel() {
    let _env = crate::storage::lock_test_env();
    let (tx, _rx) = mpsc::unbounded_channel::<ClientInputRequest>();
    let tool = BashTool::new();

    // A long-running command with a stdin channel present should be promoted
    // to the background (kept running) on timeout, not killed with an error.
    let input = json!({"command": "sleep 30", "timeout": 1000});
    let ctx = make_ctx(Some(tx));

    let result = tool
        .execute(input, ctx)
        .await
        .expect("timeout should promote to background, not error");
    assert!(
        result.output.contains("continuing in background"),
        "output should explain background promotion: {}",
        result.output
    );
    let metadata = result.metadata.expect("expected background metadata");
    assert!(result.output.contains(BACKGROUND_WAIT_GUIDANCE));
    assert!(!result.output.contains("Use `bg`"));
    assert_eq!(metadata["background"], true);
    assert_eq!(metadata["timeout_promoted"], true);
    assert_eq!(metadata["foreground_timeout_ms"], 1000);

    // Clean up the still-running background task so it does not linger.
    let task_id = metadata["task_id"]
        .as_str()
        .expect("task_id should be present");
    let _ = crate::background::global().cancel(task_id).await;
}

#[tokio::test]
async fn test_foreground_timeout_promotes_and_command_keeps_running() {
    let _env = crate::storage::lock_test_env();
    let tool = BashTool::new();
    // No stdin channel and Direct mode -> plain foreground path. The command runs
    // longer than the timeout, so it should be promoted to background and keep
    // running to completion rather than being killed at the timeout.
    let input = json!({"command": "sleep 0.5; echo fg_promote_ok", "timeout": 100});
    let ctx = make_ctx(None);

    let result = tool
        .execute(input, ctx)
        .await
        .expect("timeout should promote the still-running command to background");
    assert!(
        result.output.contains("continuing in background"),
        "output should explain background promotion: {}",
        result.output
    );
    let metadata = result.metadata.expect("expected background metadata");
    assert_eq!(metadata["background"], true);
    assert_eq!(metadata["timeout_promoted"], true);
    let task_id = metadata["task_id"]
        .as_str()
        .expect("task_id should be present")
        .to_string();

    // Promotion must retain an output artifact before returning, even though
    // this in-process path only fills it once the command finishes.
    assert!(
        crate::background::global().output(&task_id).await.is_some(),
        "output artifact should exist immediately after promotion"
    );

    // Wait for the promoted command to finish on its own.
    let mut final_status = None;
    for _ in 0..40 {
        if let Some(status) = crate::background::global().status(&task_id).await
            && status.status != BackgroundTaskStatus::Running
        {
            final_status = Some(status);
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let status = final_status.expect("promoted background task should finish");
    assert_eq!(status.status, BackgroundTaskStatus::Completed);

    let output = crate::background::global()
        .output(&task_id)
        .await
        .expect("output should exist");
    assert!(
        output.contains("fg_promote_ok"),
        "command should have continued after foreground timeout: {output}"
    );
}

#[tokio::test]
async fn test_reload_persistable_bash_continues_in_background() {
    let _env = crate::storage::lock_test_env();
    let tool = BashTool::new();
    let signal = jcode_agent_runtime::InterruptSignal::new();
    let ctx = make_agent_ctx(signal.clone());

    let signal_task = tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
        signal.fire();
    });

    let result = tool
        .execute(
            json!({"command": "sleep 1; echo reload_persist_ok", "timeout": 10000}),
            ctx,
        )
        .await
        .expect("reload-persistable command should succeed");
    signal_task.await.expect("signal task should complete");

    let metadata = result.metadata.expect("expected background metadata");
    assert_eq!(metadata["background"], true);
    assert_eq!(metadata["reload_persisted"], true);
    let task_id = metadata["task_id"]
        .as_str()
        .expect("task_id should be present")
        .to_string();
    let output_file = std::path::PathBuf::from(
        metadata["output_file"]
            .as_str()
            .expect("output_file should be present"),
    );
    let status_file = std::path::PathBuf::from(
        metadata["status_file"]
            .as_str()
            .expect("status_file should be present"),
    );

    tokio::time::sleep(std::time::Duration::from_millis(1400)).await;

    let status = crate::background::global()
        .status(&task_id)
        .await
        .expect("status should exist");
    assert_eq!(status.status, BackgroundTaskStatus::Completed);
    let output = crate::background::global()
        .output(&task_id)
        .await
        .expect("output should exist");
    assert!(output.contains("reload_persist_ok"), "output was: {output}");

    let _ = tokio::fs::remove_file(output_file).await;
    let _ = tokio::fs::remove_file(status_file).await;
}

#[tokio::test]
async fn test_reload_persistable_bash_timeout_promotes_to_background() {
    let _env = crate::storage::lock_test_env();
    let tool = BashTool::new();
    let signal = jcode_agent_runtime::InterruptSignal::new();
    let ctx = make_agent_ctx(signal);

    let result = tool
        .execute(
            json!({"command": "sleep 0.4; echo timeout_promote_ok", "timeout": 100}),
            ctx,
        )
        .await
        .expect("timeout should promote the still-running command to background");

    assert!(
        result.output.contains("continuing in background"),
        "output should explain background promotion: {}",
        result.output
    );
    assert!(
        result.output.contains("do not rerun"),
        "output should tell the agent not to rerun duplicate work: {}",
        result.output
    );

    let metadata = result.metadata.expect("expected background metadata");
    assert_eq!(metadata["background"], true);
    assert_eq!(metadata["timeout_promoted"], true);
    assert_eq!(metadata["foreground_timeout_ms"], 100);
    let task_id = metadata["task_id"]
        .as_str()
        .expect("task_id should be present")
        .to_string();
    let output_file = std::path::PathBuf::from(
        metadata["output_file"]
            .as_str()
            .expect("output_file should be present"),
    );
    let status_file = std::path::PathBuf::from(
        metadata["status_file"]
            .as_str()
            .expect("status_file should be present"),
    );

    let initial_status = crate::background::global()
        .status(&task_id)
        .await
        .expect("status should exist");
    assert_eq!(initial_status.status, BackgroundTaskStatus::Running);

    let mut final_status = None;
    for _ in 0..40 {
        let status = crate::background::global()
            .status(&task_id)
            .await
            .expect("status should exist");
        if status.status != BackgroundTaskStatus::Running {
            final_status = Some(status);
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }

    let status = final_status.expect("promoted background task should finish");
    assert_eq!(status.status, BackgroundTaskStatus::Completed);
    assert_eq!(status.exit_code, Some(0));

    let output = crate::background::global()
        .output(&task_id)
        .await
        .expect("output should exist");
    assert!(
        output.contains("timeout_promote_ok"),
        "command should have continued after foreground timeout: {output}"
    );

    let _ = tokio::fs::remove_file(output_file).await;
    let _ = tokio::fs::remove_file(status_file).await;
}

#[tokio::test]
async fn test_stderr_captured_with_stdin() {
    let _env = crate::storage::lock_test_env();
    let (tx, _rx) = mpsc::unbounded_channel::<ClientInputRequest>();
    let tool = BashTool::new();

    let input = json!({"command": "echo stderr_msg >&2", "timeout": 5000});
    let ctx = make_ctx(Some(tx));

    let result = tool.execute(input, ctx).await.unwrap();
    assert!(
        result.output.contains("stderr_msg"),
        "stderr should be captured: {}",
        result.output
    );
}

#[tokio::test]
async fn unanswered_stdin_request_closes_stdin_instead_of_hanging() {
    let _env = crate::storage::lock_test_env();
    // Client receives the request but never answers, like the TUI does.
    let (tx, mut rx) = mpsc::unbounded_channel::<ClientInputRequest>();
    let held = tokio::spawn(async move {
        let mut pending = Vec::new();
        while let Some(req) = rx.recv().await {
            pending.push(req);
        }
    });
    let tool = BashTool::new();
    let input = json!({"command": "cat; echo got_eof", "timeout": 20000});
    let started = std::time::Instant::now();
    let result = tool.execute(input, make_ctx(Some(tx))).await.unwrap();
    assert!(result.output.contains("got_eof"), "{}", result.output);
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "took {:?}",
        started.elapsed()
    );
    held.abort();
}

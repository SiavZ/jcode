// Purpose: Check background shell deadlines, output preservation and commands without a timeout.
// Invariants: Explicit timeouts report failure with exit code 124 and retain diagnostics even when both pipes close early.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/bash_tests/background_timeouts.rs
// ├── crates/jcode-app-core/src/tool/bash.rs
// ├── crates/jcode-app-core/src/tool/bash_tests.rs
// ├── crates/jcode-background-types/src/lib.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn background_deadline_survives_closed_pipes_and_preserves_diagnostics() {
    let _env = crate::storage::lock_test_env();
    let result = BashTool::new()
        .execute(
            json!({
                "command": "echo 'coverage 72% below required 80%' >&2; exec sleep 3 1>&- 2>&-",
                "run_in_background": true,
                "timeout": 500,
                "notify": false,
            }),
            make_ctx(None),
        )
        .await
        .unwrap();
    let metadata = result.metadata.unwrap();
    let id = metadata["task_id"].as_str().unwrap();
    let manager = crate::background::global();
    let finished = manager
        .wait(id, Duration::from_secs(10), false)
        .await
        .unwrap();
    assert_eq!(finished.task.status, BackgroundTaskStatus::Failed);
    assert_eq!(finished.task.exit_code, Some(124));
    assert_eq!(
        finished.task.progress.unwrap().source,
        BackgroundTaskProgressSource::ParsedOutput
    );
    let log = manager.output(id).await.unwrap();
    assert!(
        log.contains("[stderr] coverage 72% below required 80%"),
        "{log}"
    );
}

#[tokio::test]
async fn test_background_command_respects_timeout() {
    let _env = crate::storage::lock_test_env();
    let tool = BashTool::new();
    let ctx = make_ctx(None);

    let result = tool
        .execute(
            json!({
                "command": "sleep 5; echo should_not_print",
                "run_in_background": true,
                "timeout": 100,
                "notify": false,
                "wake": false,
            }),
            ctx,
        )
        .await
        .expect("background command should start");

    let metadata = result.metadata.expect("expected metadata");
    let task_id = metadata["task_id"]
        .as_str()
        .expect("task id should be present")
        .to_string();

    let mut final_status = None;
    // Wall-clock deadline rather than a fixed iteration count. The command's own
    // timeout is 100ms, but the *observation* of the resulting Failed status
    // depends on scheduler latency, and a 50 x 50ms budget starved when the full
    // suite runs in parallel on a loaded machine (issue #593). A generous
    // deadline keeps the assertion strict while removing the timing race: a real
    // regression still fails, it just is not reported as a flake.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while std::time::Instant::now() < deadline {
        let status = crate::background::global()
            .status(&task_id)
            .await
            .expect("status should exist");
        if status.status == BackgroundTaskStatus::Failed {
            final_status = Some(status);
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }

    let status = final_status.expect("background task should fail after timeout");
    assert_eq!(status.exit_code, Some(124));
    assert!(
        status
            .error
            .as_deref()
            .unwrap_or_default()
            .contains("timed out"),
        "timeout failure should be recorded: {status:?}"
    );

    let output = crate::background::global()
        .output(&task_id)
        .await
        .expect("output should exist");
    assert!(
        output.contains("timed out after 100ms"),
        "output was: {output}"
    );
    assert!(
        !output.contains("should_not_print"),
        "timed-out command should not complete normally: {output}"
    );
}

#[tokio::test]
async fn test_background_command_without_timeout_keeps_running_past_default_foreground_timeout() {
    let _env = crate::storage::lock_test_env();
    let tool = BashTool::new();
    let ctx = make_ctx(None);

    let result = tool
        .execute(
            json!({
                "command": "sleep 0.25; echo background_no_implicit_timeout_ok",
                "run_in_background": true,
                "notify": false,
                "wake": false,
            }),
            ctx,
        )
        .await
        .expect("background command should start");

    let metadata = result.metadata.expect("expected metadata");
    let task_id = metadata["task_id"]
        .as_str()
        .expect("task id should be present")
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

    let mut final_status = None;
    for _ in 0..30 {
        let status = crate::background::global()
            .status(&task_id)
            .await
            .expect("status should exist");
        if status.status != BackgroundTaskStatus::Running {
            final_status = Some(status);
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }

    let status = final_status.expect("background task should finish normally");
    assert_eq!(status.status, BackgroundTaskStatus::Completed);
    assert_eq!(status.exit_code, Some(0));

    let output = crate::background::global()
        .output(&task_id)
        .await
        .expect("output should exist");
    assert!(
        output.contains("background_no_implicit_timeout_ok"),
        "output was: {output}"
    );

    let _ = tokio::fs::remove_file(output_file).await;
    let _ = tokio::fs::remove_file(status_file).await;
}

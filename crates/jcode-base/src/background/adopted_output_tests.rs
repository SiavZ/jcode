// Purpose: Check live log preservation and terminal delivery when an adopted shell finishes.
// Invariants: Replacing the displayed result must leave the source inode readable and deliver only once.
// Outbound module/file tree:
// crates/jcode-base/src/background/adopted_output_tests.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/background/adoption.rs
// ├── crates/jcode-base/src/background/cancellation.rs
// ├── crates/jcode-base/src/background/delivery.rs
// ├── crates/jcode-base/src/background/handoff.rs
// ├── crates/jcode-base/src/background/model.rs
// ├── crates/jcode-base/src/background/registration.rs
// ├── crates/jcode-base/src/background/status.rs
// ├── crates/jcode-base/src/background/tests.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-tool-types/src/lib.rs
// ├── external: anyhow [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

/// An adopted task's output file links to its shell's live log; recording
/// the final output replaces the link and never truncates that log, which
/// the shell may still be writing under another task (e.g. across a reload).
#[cfg(unix)]
#[tokio::test]
async fn adopted_task_final_output_leaves_the_shells_live_log_intact() -> Result<()> {
    let tmp = tempdir()?;
    let manager = BackgroundTaskManager::with_output_dir(tmp.path().to_path_buf());
    let log = tmp.path().join("shell.log");
    std::fs::write(&log, "live shell log")?;
    let handoff = Arc::new(ToolHandoff::default());
    let (finish_tx, finish_rx) = tokio::sync::oneshot::channel::<()>();
    let call_log = log.clone();
    let call = tokio::spawn(handoff.scope(async move {
        ToolHandoff::set_current_output_file(&call_log);
        let _ = finish_rx.await;
        Ok(jcode_tool_types::ToolOutput::new("final output"))
    }));
    tokio::time::timeout(Duration::from_secs(2), async {
        while handoff.output_sources().is_empty() {
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await?;
    let info = manager
        .adopt_handoff(
            Some(handoff),
            "bash",
            None,
            "session-live-log",
            false,
            false,
            call,
        )
        .await;
    assert_eq!(
        manager.output(&info.task_id).await.as_deref(),
        Some("live shell log")
    );
    let _ = finish_tx.send(());
    manager
        .wait(&info.task_id, Duration::from_secs(10), false)
        .await
        .expect("adopted task should exist");
    assert_eq!(std::fs::read_to_string(&log)?, "live shell log");
    assert_eq!(
        manager.output(&info.task_id).await.as_deref(),
        Some("final output")
    );
    Ok(())
}

#[tokio::test]
async fn delivery_hold_is_process_local_owner_only_and_keeps_a_stop_passive() -> Result<()> {
    let tmp = tempdir()?;
    let manager = BackgroundTaskManager::with_output_dir(tmp.path().to_path_buf());
    let mut events = Bus::global().subscribe();
    let info = manager
        .spawn("bash", "session-hold-owner", |_| async move {
            sleep(Duration::from_secs(3600)).await;
            Ok(TaskResult::completed(Some(0)))
        })
        .await;

    // Another session's wait must not silence the owner.
    assert!(!manager.hold_delivery(&info.task_id, "session-other").await);
    assert!(
        manager
            .hold_delivery(&info.task_id, "session-hold-owner")
            .await
    );
    // Nothing on disk: a reload drops the hold and the task keeps its wake.
    let persisted = manager
        .status(&info.task_id)
        .await
        .ok_or_else(|| anyhow!("status should exist"))?;
    assert!(persisted.wake, "the hold must not be persisted");

    // A requested stop during the hold stays passive after an abandoned wait.
    assert!(manager.cancel(&info.task_id).await?);
    manager.release_delivery(&info.task_id, true).await;
    let completions = drain_completions(&mut events, &info.task_id);
    assert_eq!(
        completions
            .iter()
            .map(|event| event.wake)
            .collect::<Vec<_>>(),
        vec![false],
        "a stop never wakes the model"
    );
    Ok(())
}

// Purpose: Drive progress updates, checkpoints, timeout waits and stall watchdogs with task fixtures.
// Invariants: Keep determinate progress monotonic across concurrent changes and stop stall wakes after completion or disarm.
// Outbound module/file tree:
// crates/jcode-base/src/background/tests/progress.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/background/cancellation.rs
// ├── crates/jcode-base/src/background/delivery.rs
// ├── crates/jcode-base/src/background/model.rs
// ├── crates/jcode-base/src/background/registration.rs
// ├── crates/jcode-base/src/background/stall_watchdog.rs
// ├── crates/jcode-base/src/background/status.rs
// ├── crates/jcode-base/src/background/tests.rs
// ├── crates/jcode-base/src/bus.rs
// ├── external: anyhow [test]
// ├── external: chrono [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn update_progress_persists_status_and_emits_bus_event() -> Result<()> {
    let tmp = tempdir()?;
    let manager = BackgroundTaskManager::with_output_dir(tmp.path().to_path_buf());

    let info = manager
        .spawn_with_notify(
            "bash",
            None,
            "session-progress",
            false,
            false,
            |_output_path| async move {
                sleep(Duration::from_millis(50)).await;
                Ok(TaskResult::completed(Some(0)))
            },
        )
        .await;

    let progress = BackgroundTaskProgress {
        kind: BackgroundTaskProgressKind::Determinate,
        percent: Some(42.0),
        message: Some("Running checks".to_string()),
        current: Some(21),
        total: Some(50),
        unit: Some("tests".to_string()),
        eta_seconds: Some(8),
        updated_at: Utc::now().to_rfc3339(),
        source: BackgroundTaskProgressSource::Reported,
    };

    let mut bus_rx = Bus::global().subscribe();
    let updated = manager
        .update_progress(&info.task_id, progress.clone())
        .await
        .map_err(|err| anyhow!("update progress should succeed: {err}"))?
        .ok_or_else(|| anyhow!("task should exist"))?;

    assert_eq!(updated.progress, Some(progress.clone().normalize()));

    for _ in 0..20 {
        let event = tokio::time::timeout(Duration::from_millis(200), bus_rx.recv())
            .await
            .map_err(|err| anyhow!("timed out waiting for progress event: {err}"))?
            .map_err(|err| anyhow!("bus should stay open: {err}"))?;
        if let BusEvent::BackgroundTaskProgress(event) = event
            && event.task_id == info.task_id
        {
            assert_eq!(event.session_id, "session-progress");
            assert_eq!(event.progress, progress.normalize());
            return Ok(());
        }
    }

    Err(anyhow!(
        "progress event for task {} not received",
        info.task_id
    ))
}

#[tokio::test]
async fn update_progress_keeps_the_determinate_high_water_mark() -> Result<()> {
    let tmp = tempdir()?;
    let manager = BackgroundTaskManager::with_output_dir(tmp.path().to_path_buf());
    let info = manager
        .spawn_with_notify(
            "bash",
            None,
            "session-monotonic-progress",
            false,
            false,
            |_output_path| async move {
                sleep(Duration::from_secs(2)).await;
                Ok(TaskResult::completed(Some(0)))
            },
        )
        .await;

    let progress = |percent| BackgroundTaskProgress {
        kind: BackgroundTaskProgressKind::Determinate,
        percent: Some(percent),
        message: None,
        current: None,
        total: None,
        unit: None,
        eta_seconds: None,
        updated_at: Utc::now().to_rfc3339(),
        source: BackgroundTaskProgressSource::Reported,
    };

    manager
        .update_progress(&info.task_id, progress(60.0))
        .await?;
    let status = manager
        .update_progress(&info.task_id, progress(25.0))
        .await?
        .ok_or_else(|| anyhow!("task should exist"))?;

    assert_eq!(status.progress.and_then(|value| value.percent), Some(60.0));
    Ok(())
}

#[tokio::test]
async fn update_progress_preserves_high_water_mark_through_reported_checkpoint() -> Result<()> {
    let tmp = tempdir()?;
    let manager = BackgroundTaskManager::with_output_dir(tmp.path().to_path_buf());
    let info = manager
        .spawn_with_notify(
            "bash",
            None,
            "session-checkpoint-progress",
            false,
            false,
            |_output_path| async move {
                sleep(Duration::from_secs(2)).await;
                Ok(TaskResult::completed(Some(0)))
            },
        )
        .await;

    let mut progress = BackgroundTaskProgress {
        kind: BackgroundTaskProgressKind::Determinate,
        percent: Some(60.0),
        message: Some("running".into()),
        current: Some(6),
        total: Some(10),
        unit: Some("tests".into()),
        eta_seconds: None,
        updated_at: Utc::now().to_rfc3339(),
        source: BackgroundTaskProgressSource::Reported,
    };
    manager
        .update_progress(&info.task_id, progress.clone())
        .await?;

    progress.kind = BackgroundTaskProgressKind::Indeterminate;
    progress.percent = None;
    progress.current = None;
    progress.total = None;
    progress.unit = None;
    progress.message = Some("linking".into());
    let status = manager
        .update_checkpoint(&info.task_id, progress)
        .await?
        .ok_or_else(|| anyhow!("task should exist"))?;
    let stored = status.progress.ok_or_else(|| anyhow!("progress missing"))?;

    assert_eq!(stored.percent, Some(60.0));
    assert_eq!(stored.current, Some(6));
    assert_eq!(stored.total, Some(10));
    assert_eq!(stored.message.as_deref(), Some("linking"));
    Ok(())
}

#[tokio::test]
async fn concurrent_progress_updates_cannot_overwrite_the_high_water_mark() -> Result<()> {
    let tmp = tempdir()?;
    let manager = Arc::new(BackgroundTaskManager::with_output_dir(
        tmp.path().to_path_buf(),
    ));
    let info = manager
        .spawn_with_notify(
            "bash",
            None,
            "session-concurrent-progress",
            false,
            false,
            |_output_path| async move {
                sleep(Duration::from_secs(2)).await;
                Ok(TaskResult::completed(Some(0)))
            },
        )
        .await;

    let update = |percent| BackgroundTaskProgress {
        kind: BackgroundTaskProgressKind::Determinate,
        percent: Some(percent),
        message: None,
        current: None,
        total: None,
        unit: None,
        eta_seconds: None,
        updated_at: Utc::now().to_rfc3339(),
        source: BackgroundTaskProgressSource::Reported,
    };
    let first = manager.update_progress(&info.task_id, update(80.0));
    let second = manager.update_progress(&info.task_id, update(20.0));
    tokio::try_join!(first, second)?;

    let status = manager
        .status(&info.task_id)
        .await
        .ok_or_else(|| anyhow!("task should exist"))?;
    assert_eq!(status.progress.and_then(|value| value.percent), Some(80.0));
    Ok(())
}

#[tokio::test]
async fn wait_returns_when_task_finishes() -> Result<()> {
    let tmp = tempdir()?;
    let manager = BackgroundTaskManager::with_output_dir(tmp.path().to_path_buf());

    let info = manager
        .spawn_with_notify(
            "bash",
            None,
            "session-wait-finish",
            false,
            false,
            |output_path| async move {
                sleep(Duration::from_millis(25)).await;
                tokio::fs::write(&output_path, "done").await?;
                Ok(TaskResult::completed(Some(0)))
            },
        )
        .await;

    let wait_result = manager
        .wait(&info.task_id, Duration::from_secs(2), true)
        .await
        .ok_or_else(|| anyhow!("task should exist"))?;

    assert_eq!(wait_result.reason, BackgroundTaskWaitReason::Finished);
    assert_eq!(wait_result.task.status, BackgroundTaskStatus::Completed);
    assert_eq!(wait_result.task.exit_code, Some(0));
    Ok(())
}

#[tokio::test]
async fn wait_returns_on_progress_checkpoint() -> Result<()> {
    let tmp = tempdir()?;
    let manager = BackgroundTaskManager::with_output_dir(tmp.path().to_path_buf());

    let info = manager
        .spawn_with_notify(
            "bash",
            None,
            "session-wait-progress",
            false,
            false,
            |_output_path| async move {
                sleep(Duration::from_secs(2)).await;
                Ok(TaskResult::completed(Some(0)))
            },
        )
        .await;

    let progress = BackgroundTaskProgress {
        kind: BackgroundTaskProgressKind::Determinate,
        percent: Some(25.0),
        message: Some("checkpoint".to_string()),
        current: Some(1),
        total: Some(4),
        unit: Some("steps".to_string()),
        eta_seconds: Some(3),
        updated_at: Utc::now().to_rfc3339(),
        source: BackgroundTaskProgressSource::Reported,
    };

    let waiter = manager.wait(&info.task_id, Duration::from_secs(2), true);
    let updater = async {
        sleep(Duration::from_millis(25)).await;
        manager
            .update_progress(&info.task_id, progress.clone())
            .await
            .map_err(|err| anyhow!("progress update should succeed: {err}"))?
            .ok_or_else(|| anyhow!("task should exist"))?;
        Result::<()>::Ok(())
    };
    let (wait_result, updater_result) = tokio::join!(waiter, updater);
    updater_result?;
    let wait_result = wait_result.ok_or_else(|| anyhow!("task should exist"))?;

    assert_eq!(wait_result.reason, BackgroundTaskWaitReason::Progress);
    assert_eq!(wait_result.task.status, BackgroundTaskStatus::Running);
    assert_eq!(wait_result.task.progress, Some(progress.normalize()));
    assert!(wait_result.progress_event.is_some());
    Ok(())
}

#[tokio::test]
async fn wait_returns_on_timeout() -> Result<()> {
    let tmp = tempdir()?;
    let manager = BackgroundTaskManager::with_output_dir(tmp.path().to_path_buf());

    let info = manager
        .spawn_with_notify(
            "bash",
            None,
            "session-wait-timeout",
            false,
            false,
            |_output_path| async move {
                sleep(Duration::from_millis(250)).await;
                Ok(TaskResult::completed(Some(0)))
            },
        )
        .await;

    let wait_result = manager
        .wait(&info.task_id, Duration::from_millis(25), true)
        .await
        .ok_or_else(|| anyhow!("task should exist"))?;

    assert_eq!(wait_result.reason, BackgroundTaskWaitReason::Timeout);
    assert_eq!(wait_result.task.status, BackgroundTaskStatus::Running);
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn stall_watchdog_fires_and_wait_returns_stalled() -> Result<()> {
    let tmp = tempdir()?;
    let manager = BackgroundTaskManager::with_output_dir(tmp.path().to_path_buf());

    let info = manager
        .spawn_with_notify(
            "bash",
            Some("quiet task".to_string()),
            "session-stall-fire",
            false,
            false,
            |_output_path| async move {
                // Hang well past the stall window without producing output.
                sleep(Duration::from_secs(3600)).await;
                Ok(TaskResult::completed(Some(0)))
            },
        )
        .await;

    // Requested window below the minimum is clamped up.
    let effective = manager
        .arm_stall_watchdog(&info.task_id, 1)
        .await
        .ok_or_else(|| anyhow!("watchdog should arm on a running task"))?;
    assert_eq!(effective, BackgroundTaskManager::MIN_STALL_WAKE_SECONDS);

    let status = manager
        .status(&info.task_id)
        .await
        .ok_or_else(|| anyhow!("status should exist"))?;
    assert_eq!(status.stall_wake_seconds, Some(effective));

    let wait_result = manager
        .wait(&info.task_id, Duration::from_secs(600), false)
        .await
        .ok_or_else(|| anyhow!("task should exist"))?;
    assert_eq!(wait_result.reason, BackgroundTaskWaitReason::Stalled);
    assert_eq!(wait_result.task.status, BackgroundTaskStatus::Running);

    manager.cancel(&info.task_id).await?;
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn stall_watchdog_does_not_fire_for_task_that_finishes() -> Result<()> {
    let tmp = tempdir()?;
    let manager = BackgroundTaskManager::with_output_dir(tmp.path().to_path_buf());
    let mut bus_rx = Bus::global().subscribe();

    let info = manager
        .spawn_with_notify(
            "bash",
            None,
            "session-stall-no-fire",
            false,
            false,
            |output_path| async move {
                sleep(Duration::from_secs(10)).await;
                tokio::fs::write(&output_path, "done").await?;
                Ok(TaskResult::completed(Some(0)))
            },
        )
        .await;

    manager
        .arm_stall_watchdog(&info.task_id, 30)
        .await
        .ok_or_else(|| anyhow!("watchdog should arm on a running task"))?;

    let wait_result = manager
        .wait(&info.task_id, Duration::from_secs(600), false)
        .await
        .ok_or_else(|| anyhow!("task should exist"))?;
    assert_eq!(wait_result.reason, BackgroundTaskWaitReason::Finished);

    // Give the watchdog time to notice the terminal status and exit.
    sleep(Duration::from_secs(30)).await;
    while let Ok(event) = bus_rx.try_recv() {
        if let BusEvent::BackgroundTaskStalled(event) = event {
            assert_ne!(
                event.task_id, info.task_id,
                "watchdog must not fire for a task that finished within its window"
            );
        }
    }
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn disarm_stall_watchdog_clears_state() -> Result<()> {
    let tmp = tempdir()?;
    let manager = BackgroundTaskManager::with_output_dir(tmp.path().to_path_buf());

    let info = manager
        .spawn_with_notify(
            "bash",
            None,
            "session-stall-disarm",
            false,
            false,
            |_output_path| async move {
                sleep(Duration::from_secs(3600)).await;
                Ok(TaskResult::completed(Some(0)))
            },
        )
        .await;

    manager
        .arm_stall_watchdog(&info.task_id, 45)
        .await
        .ok_or_else(|| anyhow!("watchdog should arm"))?;
    assert!(manager.disarm_stall_watchdog(&info.task_id).await);

    let status = manager
        .status(&info.task_id)
        .await
        .ok_or_else(|| anyhow!("status should exist"))?;
    assert_eq!(status.stall_wake_seconds, None);

    manager.cancel(&info.task_id).await?;
    Ok(())
}

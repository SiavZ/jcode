// Purpose: Exercise live, detached and adopted cancellation together with held delivery.
// Invariants: Stop detached children, suppress duplicate wakes after sweeps and ignore progress on settled tasks.
// Outbound module/file tree:
// crates/jcode-base/src/background/tests/cancellation.rs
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
// ├── crates/jcode-base/src/platform.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tool-types/src/lib.rs
// ├── external: anyhow [test]
// ├── external: chrono [test]
// ├── external: libc [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn cancel_publishes_completion_once_without_waking() -> Result<()> {
    let tmp = tempdir()?;
    let manager = BackgroundTaskManager::with_output_dir(tmp.path().to_path_buf());
    let mut events = Bus::global().subscribe();
    let info = manager
        .spawn_with_notify(
            "bash",
            None,
            "session-cancel-publish",
            true,
            true,
            |_output_path| async move {
                sleep(Duration::from_secs(3600)).await;
                Ok(TaskResult::completed(Some(0)))
            },
        )
        .await;

    assert!(manager.cancel(&info.task_id).await?);
    assert!(!manager.cancel(&info.task_id).await?);
    assert_eq!(manager.sweep().await, 1);

    let completions = drain_completions(&mut events, &info.task_id);
    assert_eq!(
        completions.len(),
        1,
        "exactly one completion: {completions:?}"
    );
    let completion = &completions[0];
    assert_eq!(completion.status, BackgroundTaskStatus::Failed);
    assert!(completion.notify, "UIs still settle the task row");
    assert!(!completion.wake, "a requested stop must not wake the model");
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn detached_cancel_publishes_once_even_after_sweep() -> Result<()> {
    use std::os::unix::process::CommandExt;

    let tmp = tempdir()?;
    let manager = BackgroundTaskManager::with_output_dir(tmp.path().to_path_buf());
    let mut events = Bus::global().subscribe();
    let mut child = jcode_env::command("sleep")
        .arg("60")
        .process_group(0)
        .spawn()
        .map_err(|err| anyhow!("spawn child: {err}"))?;
    let info = manager.reserve_task_info();
    manager
        .register_detached_task(
            &info,
            "bash",
            None,
            "session-detached-cancel",
            child.id(),
            &Utc::now().to_rfc3339(),
            true,
            true,
        )
        .await;

    assert!(
        manager
            .cancel_with_grace(&info.task_id, Duration::from_millis(50))
            .await?
    );
    let _ = child.wait();
    manager.sweep().await;
    let status = manager
        .status(&info.task_id)
        .await
        .ok_or_else(|| anyhow!("status should exist"))?;
    assert_eq!(status.error.as_deref(), Some("Cancelled by user"));

    let completions = drain_completions(&mut events, &info.task_id);
    assert_eq!(
        completions.len(),
        1,
        "exactly one completion: {completions:?}"
    );
    assert!(
        !completions[0].wake,
        "a requested stop must not wake the model"
    );
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn cancelling_an_adopted_call_stops_its_detached_child() -> Result<()> {
    use std::os::unix::process::CommandExt;

    let tmp = tempdir()?;
    let manager = BackgroundTaskManager::with_output_dir(tmp.path().to_path_buf());
    let child = jcode_env::command("sleep")
        .arg("60")
        .process_group(0)
        .spawn()
        .map_err(|err| anyhow!("spawn child: {err}"))?;
    let pid = child.id();
    let handoff = Arc::new(ToolHandoff::default());
    let call = tokio::spawn(handoff.scope(async move {
        // Like bash's detached waiter: hold the child and wait on it.
        let _child = child;
        let _process = ToolHandoff::track_current_process(pid);
        sleep(Duration::from_secs(3600)).await;
        Ok(jcode_tool_types::ToolOutput::new("unreachable"))
    }));
    let info = manager
        .adopt_handoff(
            Some(Arc::clone(&handoff)),
            "bash",
            None,
            "session-handoff-cancel",
            true,
            true,
            call,
        )
        .await;
    tokio::time::timeout(Duration::from_secs(2), async {
        while handoff.pids().is_empty() {
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await?;

    assert!(
        manager
            .cancel_with_grace(&info.task_id, Duration::from_millis(50))
            .await?
    );
    let stopped = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let _ = crate::platform::try_reap_child_process(pid);
            if !crate::platform::is_process_running(pid) {
                break;
            }
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    if stopped.is_err() {
        let _ = crate::platform::signal_detached_process_group(pid, libc::SIGKILL);
    }
    assert!(stopped.is_ok(), "cancel must stop the detached child");
    Ok(())
}

#[tokio::test]
async fn held_delivery_publishes_once_without_waking_until_released() -> Result<()> {
    let tmp = tempdir()?;
    let manager = BackgroundTaskManager::with_output_dir(tmp.path().to_path_buf());
    let mut events = Bus::global().subscribe();
    let mut abandoned_events = Bus::global().subscribe();
    let mut infos = Vec::new();
    for _ in 0..2 {
        let (finish_tx, finish_rx) = tokio::sync::oneshot::channel::<()>();
        let info = manager
            .spawn("bash", "session-held-delivery", |_| async move {
                let _ = finish_rx.await;
                Ok(TaskResult::completed(Some(0)))
            })
            .await;
        assert!(
            manager
                .hold_delivery(&info.task_id, "session-held-delivery")
                .await
        );
        let _ = finish_tx.send(());
        infos.push(info);
    }
    for info in &infos {
        manager
            .wait(&info.task_id, Duration::from_secs(5), false)
            .await;
    }
    sleep(Duration::from_millis(50)).await;

    // A waiter that returns the result releases without delivering again.
    let returned = manager.release_delivery(&infos[0].task_id, false).await;
    assert_eq!(
        returned.map(|task| task.status),
        Some(BackgroundTaskStatus::Completed)
    );
    let completions = drain_completions(&mut events, &infos[0].task_id);
    assert_eq!(completions.len(), 1, "exactly one: {completions:?}");
    assert!(!completions[0].wake, "the waiter's reply is the delivery");

    // An abandoned waiter hands the completion back to the model.
    manager.release_delivery(&infos[1].task_id, true).await;
    let completions = drain_completions(&mut abandoned_events, &infos[1].task_id);
    assert_eq!(
        completions
            .iter()
            .map(|event| event.wake)
            .collect::<Vec<_>>(),
        vec![false, true]
    );
    Ok(())
}

#[tokio::test]
async fn progress_after_a_task_settled_is_ignored() -> Result<()> {
    let tmp = tempdir()?;
    let manager = BackgroundTaskManager::with_output_dir(tmp.path().to_path_buf());
    let info = manager
        .spawn("bash", "session-late-progress", |_| async move {
            Ok(TaskResult::completed(Some(0)))
        })
        .await;
    manager
        .wait(&info.task_id, Duration::from_secs(5), false)
        .await;
    let mut events = Bus::global().subscribe();
    let late = BackgroundTaskProgress {
        kind: BackgroundTaskProgressKind::Determinate,
        percent: Some(99.0),
        message: None,
        current: None,
        total: None,
        unit: None,
        eta_seconds: None,
        updated_at: Utc::now().to_rfc3339(),
        source: BackgroundTaskProgressSource::ParsedOutput,
    };
    let status = manager
        .update_progress(&info.task_id, late)
        .await?
        .ok_or_else(|| anyhow!("task should exist"))?;
    assert_eq!(status.status, BackgroundTaskStatus::Completed);
    assert!(status.progress.is_none());
    while let Ok(event) = events.try_recv() {
        if let BusEvent::BackgroundTaskProgress(event) = event {
            assert_ne!(event.task_id, info.task_id, "late progress was published");
        }
    }
    Ok(())
}

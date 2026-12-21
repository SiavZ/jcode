// Purpose: Exercise cancellation and reload between status persistence and completion delivery.
// Invariants: A cancelled registration cannot strand a running file and settlement must have one publisher.
// Outbound module/file tree:
// crates/jcode-base/src/background/claim_tests.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/background/adoption.rs
// ├── crates/jcode-base/src/background/cancellation.rs
// ├── crates/jcode-base/src/background/model.rs
// ├── crates/jcode-base/src/background/registration.rs
// ├── crates/jcode-base/src/background/reload.rs
// ├── crates/jcode-base/src/background/status.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-tool-types/src/lib.rs
// ├── external: anyhow [test]
// ├── external: futures [test]
// ├── external: libc [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;
use crate::bus::{Bus, BusEvent};
use std::time::Duration;
use tempfile::tempdir;

async fn completion_for(
    events: &mut tokio::sync::broadcast::Receiver<BusEvent>,
    task_id: &str,
) -> Result<BackgroundTaskCompleted> {
    Ok(tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Ok(BusEvent::BackgroundTaskCompleted(event)) = events.recv().await
                && event.task_id == task_id
            {
                break event;
            }
        }
    })
    .await?)
}

fn assert_no_completion(events: &mut tokio::sync::broadcast::Receiver<BusEvent>, task_id: &str) {
    while let Ok(event) = events.try_recv() {
        if let BusEvent::BackgroundTaskCompleted(event) = event {
            assert_ne!(event.task_id, task_id, "completion delivered twice");
        }
    }
}

/// A task whose completion job saved its terminal status and is now held
/// reading its output (a FIFO), so it has not claimed its live-map entry yet.
#[cfg(unix)]
async fn finished_task_reading_output(
    manager: &BackgroundTaskManager,
    session: &str,
    result: TaskResult,
) -> Result<(BackgroundTaskInfo, TaskStatusFile, std::fs::File)> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
    let info = manager
        .spawn_with_notify(session, None, session, true, true, |output| async move {
            let path = CString::new(output.as_os_str().as_bytes())?;
            // SAFETY: the owned temporary path is NUL-terminated and mode is private.
            if unsafe { libc::mkfifo(path.as_ptr(), 0o600) } != 0 {
                return Err(std::io::Error::last_os_error().into());
            }
            let _ = ready_tx.send(());
            Ok(result)
        })
        .await;
    ready_rx.await?;
    let saved = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(status) = manager.status(&info.task_id).await
                && status.status != BackgroundTaskStatus::Running
            {
                break status;
            }
            tokio::task::yield_now().await;
        }
    })
    .await?;
    let output = info.output_file.clone();
    // Pair with the real completion read, then keep it waiting for EOF.
    let writer = tokio::time::timeout(
        Duration::from_secs(5),
        tokio::task::spawn_blocking(move || std::fs::OpenOptions::new().write(true).open(output)),
    )
    .await???;
    Ok((info, saved, writer))
}

#[cfg(unix)]
#[tokio::test]
async fn cancellation_preserves_finished_result_while_output_is_being_read() -> Result<()> {
    use std::io::Write;
    // Only a failed result's preview leads with its saved reason.
    for (result, preview) in [
        (TaskResult::completed(Some(0)), "original task output"),
        (
            TaskResult::failed(Some(7), "original tool failure"),
            "Error: original tool failure\noriginal task output",
        ),
        (
            TaskResult::superseded(Some(9), "original supersession"),
            "original task output",
        ),
    ] {
        let tmp = tempdir()?;
        let manager = BackgroundTaskManager::with_output_dir(tmp.path().into());
        let mut events = Bus::global().subscribe();
        let (info, saved, mut writer) =
            finished_task_reading_output(&manager, "finished-cancel", result).await?;
        let before = tokio::fs::read(&info.status_file).await?;
        let cancelled =
            tokio::time::timeout(Duration::from_secs(5), manager.cancel(&info.task_id)).await;
        let after = tokio::fs::read(&info.status_file).await?;
        writer.write_all(b"original task output")?;
        drop(writer);
        let cancelled = cancelled??;
        let delivered = completion_for(&mut events, &info.task_id).await?;
        assert!(!cancelled, "a finished result must not be cancelled");
        assert_eq!(
            after, before,
            "cancellation overwrote the saved final result"
        );
        assert_eq!(delivered.status, saved.status);
        assert_eq!(delivered.exit_code, saved.exit_code);
        assert_eq!(delivered.output_preview, preview);
        assert!(delivered.notify && delivered.wake);
        assert_eq!(Some(delivered.duration_secs), saved.duration_secs);
        assert!(!manager.is_live_task(&info.task_id));
        assert_no_completion(&mut events, &info.task_id);
    }
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn reload_preserves_a_saved_completion_that_was_not_yet_delivered() -> Result<()> {
    use std::io::Write;
    for (result, terminal, exit_code) in [
        (
            TaskResult::completed(Some(0)),
            BackgroundTaskStatus::Completed,
            Some(0),
        ),
        (
            TaskResult::failed(Some(23), "real failure"),
            BackgroundTaskStatus::Failed,
            Some(23),
        ),
    ] {
        let tmp = tempdir()?;
        let manager = BackgroundTaskManager::with_output_dir(tmp.path().into());
        let mut events = Bus::global().subscribe();
        let (info, saved, mut writer) =
            finished_task_reading_output(&manager, "queued-completion", result).await?;
        // The held completion job keeps its FIFO; reload reads the real output.
        std::fs::remove_file(&info.output_file)?;
        std::fs::write(&info.output_file, "real completion output")?;
        let finalized = tokio::time::timeout(
            Duration::from_secs(5),
            manager.abort_live_tasks_for_reload_with_grace(Duration::ZERO),
        )
        .await?;
        writer.write_all(b"late")?;
        drop(writer);
        assert_eq!(finalized, 0, "keep the real terminal result");
        let pending = manager
            .take_reload_pending_completions("queued-completion")
            .await;
        assert_eq!(
            pending.len(),
            1,
            "reload lost an undelivered terminal result"
        );
        assert_eq!(pending[0].task_id, info.task_id);
        assert_eq!(pending[0].status, terminal);
        assert_eq!(pending[0].exit_code, exit_code);
        assert_eq!(Some(pending[0].duration_secs), saved.duration_secs);
        assert_eq!(pending[0].output_preview, "real completion output");
        assert!(pending[0].notify && pending[0].wake);
        // Let the held job finish; it lost its claim and must stay silent.
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_no_completion(&mut events, &info.task_id);
        let kept = manager.status(&info.task_id).await.unwrap();
        assert_eq!(
            (kept.status, kept.exit_code),
            (saved.status, saved.exit_code)
        );
    }
    Ok(())
}

#[tokio::test]
async fn reload_does_not_repeat_an_already_published_completion() -> Result<()> {
    let dir = tempdir()?;
    let manager = BackgroundTaskManager::with_output_dir(dir.path().into());
    let mut events = Bus::global().subscribe();
    let info = manager
        .spawn_with_notify(
            "reload-delivered-test",
            None,
            "already-delivered",
            true,
            true,
            |_| async { Ok(TaskResult::completed(Some(0))) },
        )
        .await;
    completion_for(&mut events, &info.task_id).await?;
    assert_eq!(manager.abort_live_tasks_for_reload().await, 0);
    assert!(
        manager
            .take_reload_pending_completions("already-delivered")
            .await
            .is_empty()
    );
    Ok(())
}

async fn cancelled_registration(adopt: bool) -> Result<()> {
    use std::future::Future;
    let tmp = tempdir()?;
    let manager = BackgroundTaskManager::with_output_dir(tmp.path().into());
    {
        // Hold the live map so registration stops at its first contended step.
        let map = manager.tasks.read().await;
        let registration: std::pin::Pin<Box<dyn Future<Output = BackgroundTaskInfo> + Send>> =
            if adopt {
                let work =
                    tokio::spawn(std::future::pending::<Result<jcode_tool_types::ToolOutput>>());
                Box::pin(manager.adopt("registration-test", "cancelled-adoption", work))
            } else {
                Box::pin(manager.spawn("registration-test", "cancelled-spawn", |_| {
                    std::future::pending()
                }))
            };
        let mut registration = registration;
        assert!(futures::poll!(&mut registration).is_pending());
        drop(registration);
        drop(map);
    }
    tokio::task::yield_now().await;
    for entry in std::fs::read_dir(tmp.path())? {
        let path = entry?.path();
        if !path.to_string_lossy().ends_with(".status.json") {
            continue;
        }
        let status: TaskStatusFile = serde_json::from_slice(&std::fs::read(&path)?)?;
        assert!(
            status.status != BackgroundTaskStatus::Running || manager.is_live_task(&status.task_id),
            "cancelled registration left an unowned Running snapshot"
        );
    }
    Ok(())
}

#[tokio::test]
async fn cancelled_spawn_registration_cannot_leave_unowned_running_status() -> Result<()> {
    cancelled_registration(false).await
}

#[tokio::test]
async fn cancelled_adoption_registration_cannot_leave_unowned_running_status() -> Result<()> {
    cancelled_registration(true).await
}

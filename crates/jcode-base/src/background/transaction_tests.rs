// Purpose: Drop callers while delivery updates or status reconciliations are queued.
// Invariants: The owned job must keep serialization and deliver the settled result despite caller cancellation.
// Outbound module/file tree:
// crates/jcode-base/src/background/transaction_tests.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/background/cancellation.rs
// ├── crates/jcode-base/src/background/delivery.rs
// ├── crates/jcode-base/src/background/model.rs
// ├── crates/jcode-base/src/background/registration.rs
// ├── crates/jcode-base/src/background/status.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/platform.rs
// ├── external: anyhow [test]
// ├── external: chrono [test]
// ├── external: futures [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;
use tempfile::tempdir;

#[test]
fn cancelled_delivery_update_preserves_live_completion_preferences() -> Result<()> {
    use crate::background::TaskResult;
    use crate::bus::{Bus, BusEvent};
    use std::{sync::Arc, time::Duration};

    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .max_blocking_threads(1)
        .build()?
        .block_on(async {
            let tmp = tempdir()?;
            let manager = Arc::new(BackgroundTaskManager::with_output_dir(tmp.path().into()));
            let mut events = Bus::global().subscribe();
            let (finish, finished) = tokio::sync::oneshot::channel();
            let info = manager
                .spawn_with_notify(
                    "cancelled-delivery",
                    None,
                    "delivery-update",
                    false,
                    false,
                    |_| async move {
                        finished.await?;
                        Ok(TaskResult::completed(Some(0)))
                    },
                )
                .await;
            let mut update = Box::pin(manager.update_delivery(&info.task_id, true, true));
            // Queue the second blocker behind the initial read before that read may
            // run, so the status write can only queue behind the blocker.
            let (release, started, blocker) = hold_blocking_thread();
            started.await?;
            assert!(futures::poll!(&mut update).is_pending());
            tokio::task::yield_now().await;
            let (release_write, write_held, write_blocker) = hold_blocking_thread();
            release.send(())?;
            blocker.await??;
            write_held.await?;
            assert!(futures::poll!(&mut update).is_pending());
            tokio::task::yield_now().await;
            cancel_queued_call(update, release_write, write_blocker).await?;
            let saved = tokio::time::timeout(Duration::from_secs(5), async {
                loop {
                    let saved = manager.status(&info.task_id).await.unwrap();
                    if saved.notify && saved.wake {
                        break saved;
                    }
                    tokio::task::yield_now().await;
                }
            })
            .await?;
            let live = *manager
                .tasks
                .read()
                .await
                .get(&info.task_id)
                .unwrap()
                .delivery_flags
                .borrow();
            finish.send(()).unwrap();
            let completion = tokio::time::timeout(Duration::from_secs(5), async {
                loop {
                    if let Ok(BusEvent::BackgroundTaskCompleted(event)) = events.recv().await
                        && event.task_id == info.task_id
                    {
                        break event;
                    }
                }
            })
            .await?;
            assert!(saved.notify && saved.wake);
            assert_eq!(
                live,
                (true, true),
                "saved delivery preferences were lost by the live owner"
            );
            assert!(completion.notify && completion.wake);
            Ok::<_, anyhow::Error>(())
        })
}

type Blocker = tokio::task::JoinHandle<std::result::Result<(), std::sync::mpsc::RecvTimeoutError>>;

/// Occupies the only blocking thread until released.
fn hold_blocking_thread() -> (
    std::sync::mpsc::Sender<()>,
    tokio::sync::oneshot::Receiver<()>,
    Blocker,
) {
    let (release, blocked) = std::sync::mpsc::channel();
    let (entered, started) = tokio::sync::oneshot::channel();
    let blocker = tokio::task::spawn_blocking(move || {
        entered.send(()).unwrap();
        blocked.recv_timeout(std::time::Duration::from_secs(5))
    });
    (release, started, blocker)
}

async fn cancel_queued_call<F>(
    future: F,
    release: std::sync::mpsc::Sender<()>,
    blocker: Blocker,
) -> Result<()> {
    drop(future);
    release.send(())?;
    blocker.await??;
    tokio::task::spawn_blocking(|| ()).await?;
    Ok(())
}

#[test]
fn cancelled_status_read_still_delivers_detached_completion() -> Result<()> {
    use crate::bus::{Bus, BusEvent};
    use std::time::Duration;

    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .max_blocking_threads(1)
        .build()?
        .block_on(async {
            for exit in [0, 7] {
                let tmp = tempdir()?;
                let manager = BackgroundTaskManager::with_output_dir(tmp.path().into());
                let info = manager.reserve_task_info();
                let running: crate::background::TaskStatusFile = serde_json::from_value(serde_json::json!({
                    "task_id": info.task_id, "tool_name": "bash", "session_id": "detached-status",
                    "status": BackgroundTaskStatus::Running, "started_at": chrono::Utc::now().to_rfc3339(),
                    "detached": true, "pid": 100_000_000, "notify": true, "wake": true,
                }))?;
                assert!(!crate::platform::is_process_running(100_000_000));
                std::fs::write(&info.status_file, serde_json::to_vec_pretty(&running)?)?;
                let output = format!("detached output\n{}{} ---\n", crate::background::model::EXIT_MARKER_PREFIX, exit);
                std::fs::write(&info.output_file, &output)?;
                let mut events = Bus::global().subscribe();
                let mut status = Box::pin(manager.status(&info.task_id));
                // Complete the status and output reads before pausing the final write.
                for _ in 0..2 {
                    let (release, blocked) = std::sync::mpsc::channel();
                    let (entered, started) = tokio::sync::oneshot::channel();
                    let blocker = tokio::task::spawn_blocking(move || {
                        entered.send(()).unwrap();
                        blocked.recv_timeout(Duration::from_secs(5))
                    });
                    started.await?;
                    assert!(futures::poll!(&mut status).is_pending());
                    release.send(())?;
                    blocker.await??;
                    tokio::task::spawn_blocking(|| ()).await?;
                }
                let (release, blocked) = std::sync::mpsc::channel();
                let (entered, started) = tokio::sync::oneshot::channel();
                let blocker = tokio::task::spawn_blocking(move || {
                    entered.send(()).unwrap();
                    blocked.recv_timeout(Duration::from_secs(5))
                });
                started.await?;
                assert!(futures::poll!(&mut status).is_pending());
                cancel_queued_call(status, release, blocker).await?;
                let delivered = tokio::time::timeout(Duration::from_secs(1), async {
                    loop {
                        if let Ok(BusEvent::BackgroundTaskCompleted(event)) = events.recv().await
                            && event.task_id == info.task_id { break event; }
                    }
                }).await;
                assert!(delivered.is_ok(), "cancelled status request lost the detached completion");
                let delivered = delivered?;
                let saved: crate::background::TaskStatusFile = serde_json::from_slice(&std::fs::read(&info.status_file)?)?;
                assert_eq!(saved.exit_code, Some(exit), "test must cancel the pending final write");
                assert_ne!(saved.status, BackgroundTaskStatus::Running);

                assert_eq!(delivered.status, saved.status);
                assert_eq!(delivered.exit_code, Some(exit));
                assert!(delivered.notify && delivered.wake);
                assert_eq!(delivered.output_preview, output);
                let again = manager.status(&info.task_id).await.unwrap();
                assert_eq!(again.status, saved.status);
                while let Ok(event) = events.try_recv() {
                    assert!(!matches!(event, BusEvent::BackgroundTaskCompleted(c) if c.task_id == info.task_id), "completion repeated");
                }
            }
            Ok::<_, anyhow::Error>(())
        })
}
#[test]
fn cancelled_orphan_reconciliation_keeps_its_callers_status_lock() -> Result<()> {
    use std::{sync::Arc, time::Duration};
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .max_blocking_threads(1)
        .build()?
        .block_on(async {
            let tmp = tempdir()?;
            let manager = Arc::new(BackgroundTaskManager::with_output_dir(tmp.path().into()));
            let info = manager.reserve_task_info();
            let running: crate::background::TaskStatusFile = serde_json::from_value(serde_json::json!({
                "task_id": info.task_id, "tool_name": "bash", "session_id": "orphan-lock",
                "status": BackgroundTaskStatus::Running, "started_at": chrono::Utc::now().to_rfc3339(),
                "owner_pid": std::process::id(), "owner_instance": "previous-process-image",
                "notify": false, "wake": false,
            }))?;
            std::fs::write(&info.status_file, serde_json::to_vec_pretty(&running)?)?;
            std::fs::write(&info.output_file, "orphan output")?;
            let mut request = Box::pin(manager.status(&info.task_id));
            let mut observed_owned_io = false;
            // Output now reads before taking the status lock. Gate on actual
            // ownership rather than assuming a fixed number of I/O stages.
            for _stage in 0..8 {
                let (release, blocked) = std::sync::mpsc::channel();
                let (entered, started) = tokio::sync::oneshot::channel();
                let blocker = tokio::task::spawn_blocking(move || {
                    entered.send(()).unwrap();
                    blocked.recv_timeout(Duration::from_secs(5))
                });
                started.await?;
                assert!(futures::poll!(&mut request).is_pending());
                tokio::task::yield_now().await;
                if manager.progress_updates.try_lock().is_err() {
                    observed_owned_io = true;
                    drop(request);
                    let retained = manager.progress_updates.try_lock().is_err();
                    let newer = manager.update_delivery(&info.task_id, true, true);
                    tokio::pin!(newer);
                    assert!(futures::poll!(&mut newer).is_pending());
                    release.send(())?;
                    blocker.await??;
                    let updated = newer.await?.unwrap();
                    tokio::task::spawn_blocking(|| ()).await?;
                    assert_eq!(updated.status, BackgroundTaskStatus::Failed);
                    assert!(updated.notify && updated.wake);
                    let saved: crate::background::TaskStatusFile = serde_json::from_slice(&std::fs::read(&info.status_file)?)?;
                    assert_eq!(saved.status, BackgroundTaskStatus::Failed);
                    assert!(saved.notify && saved.wake);
                    assert!(retained, "cancelled orphan writer released its caller's status lock");
                    break;
                }
                release.send(())?;
                blocker.await??;
                tokio::task::spawn_blocking(|| ()).await?;
            }
            assert!(observed_owned_io, "orphan reconciliation never reached owned status I/O");
            Ok::<_, anyhow::Error>(())
        })
}

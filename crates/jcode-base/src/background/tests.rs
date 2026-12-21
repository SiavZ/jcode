// Purpose: Exercise spawn and adoption ownership, start events, cancellation, delivery subscriptions and map pruning.
// Invariants: Check actual owner teardown and verify completion preferences across registration races.
// Outbound module/file tree:
// crates/jcode-base/src/background/tests.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/background/adopted_output_tests.rs
// ├── crates/jcode-base/src/background/adoption.rs
// ├── crates/jcode-base/src/background/cancellation.rs
// ├── crates/jcode-base/src/background/delivery.rs
// ├── crates/jcode-base/src/background/model.rs
// ├── crates/jcode-base/src/background/registration.rs
// ├── crates/jcode-base/src/background/reload.rs
// ├── crates/jcode-base/src/background/snapshots.rs
// ├── crates/jcode-base/src/background/stall_watchdog.rs
// ├── crates/jcode-base/src/background/status.rs
// ├── crates/jcode-base/src/background/tests/cancellation.rs
// ├── crates/jcode-base/src/background/tests/progress.rs
// ├── crates/jcode-base/src/background/tests/recovery.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-tool-types/src/lib.rs
// ├── external: anyhow [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-base/src/background/tests.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/background/adopted_output_tests.rs
// ├── crates/jcode-base/src/background/tests/cancellation.rs
// ├── crates/jcode-base/src/background/tests/progress.rs
// └── crates/jcode-base/src/background/tests/recovery.rs
use super::*;
use crate::bus::{BackgroundTaskProgressKind, BackgroundTaskProgressSource, BusEvent};
use anyhow::anyhow;
use tempfile::tempdir;
use tokio::time::{Duration, sleep};

#[tokio::test]
async fn silent_background_task_still_publishes_started_activity() {
    let mut events = Bus::global().subscribe();
    BackgroundTaskManager::publish_task_started_activity(
        "silent-start",
        "bash",
        Some("silent work"),
        "silent-session",
        false,
    );
    let activity = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if let Ok(BusEvent::UiActivity(activity)) = events.recv().await
                && activity.session_id.as_deref() == Some("silent-session")
            {
                break activity;
            }
        }
    })
    .await
    .expect("silent start must be published");
    assert!(activity.message.contains("`silent-start`"));
    assert!(activity.message.contains("`silent work`"));
}

struct SignalDrop(Option<tokio::sync::oneshot::Sender<()>>);

impl Drop for SignalDrop {
    fn drop(&mut self) {
        if let Some(tx) = self.0.take() {
            let _ = tx.send(());
        }
    }
}

async fn assert_adopted_owner_cancelled(reload: bool) -> Result<()> {
    let tmp = tempdir()?;
    let manager = BackgroundTaskManager::with_output_dir(tmp.path().to_path_buf());
    let (dropped_tx, dropped_rx) = tokio::sync::oneshot::channel();
    // Capture the guard before spawn so even an unpolled task owns its work.
    let owner = SignalDrop(Some(dropped_tx));
    let handle = tokio::spawn(async move {
        let _owner = owner;
        std::future::pending::<()>().await;
        Ok(jcode_tool_types::ToolOutput::new("unreachable"))
    });
    let info = manager.adopt("agentgrep", "cancel-owner", handle).await;
    if reload {
        assert_eq!(
            manager
                .abort_live_tasks_for_reload_with_grace(Duration::ZERO)
                .await,
            1
        );
    } else {
        assert!(manager.cancel(&info.task_id).await?);
    }
    tokio::time::timeout(Duration::from_secs(5), dropped_rx)
        .await
        .expect("aborting the background wrapper must drop the adopted owner")?;
    Ok(())
}

#[tokio::test]
async fn adopted_task_cancellation_drops_actual_owner() -> Result<()> {
    assert_adopted_owner_cancelled(false).await
}

#[tokio::test]
async fn cancel_publishes_background_task_completed_event() -> Result<()> {
    let tmp = tempdir()?;
    let manager = BackgroundTaskManager::with_output_dir(tmp.path().to_path_buf());
    let mut rx = Bus::global().subscribe();
    let handle = tokio::spawn(async move {
        std::future::pending::<()>().await;
        Ok(jcode_tool_types::ToolOutput::new("unreachable"))
    });
    let info = manager.adopt("bash", "cancel-bus-event", handle).await;
    assert!(manager.cancel(&info.task_id).await?);

    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        assert!(
            !remaining.is_zero(),
            "timed out waiting for BackgroundTaskCompleted"
        );
        match tokio::time::timeout(remaining, rx.recv()).await {
            Ok(Ok(BusEvent::BackgroundTaskCompleted(ev))) if ev.task_id == info.task_id => {
                assert_eq!(ev.status, BackgroundTaskStatus::Failed);
                assert_eq!(ev.output_preview, "Cancelled by user");
                break;
            }
            Ok(Ok(_)) | Ok(Err(tokio::sync::broadcast::error::RecvError::Lagged(_))) => continue,
            other => panic!("unexpected bus recv result: {other:?}"),
        }
    }
    Ok(())
}

#[tokio::test]
async fn adopted_task_reload_drops_owner() -> Result<()> {
    assert_adopted_owner_cancelled(true).await
}

#[tokio::test]
async fn adopted_task_output_exists_while_running_and_is_replaced_on_completion() -> Result<()> {
    let tmp = tempdir()?;
    let manager = BackgroundTaskManager::with_output_dir(tmp.path().to_path_buf());
    let (finish_tx, finish_rx) = tokio::sync::oneshot::channel();
    let handle = tokio::spawn(async move {
        finish_rx.await?;
        Ok(jcode_tool_types::ToolOutput::new("complete output\n"))
    });

    let info = manager
        .adopt_with_options("bash", None, "session-adopt-output", false, false, handle)
        .await;

    // Keep the adopted work blocked so this checks Running, not a lucky completion.
    assert_eq!(
        manager.status(&info.task_id).await.unwrap().status,
        BackgroundTaskStatus::Running
    );
    assert!(info.output_file.is_file());
    assert_eq!(manager.output(&info.task_id).await.as_deref(), Some(""));

    finish_tx.send(()).unwrap();
    let finished = manager
        .wait(&info.task_id, Duration::from_secs(5), false)
        .await
        .expect("adopted task should exist");
    assert_eq!(finished.task.status, BackgroundTaskStatus::Completed);
    assert_eq!(
        manager.output(&info.task_id).await.as_deref(),
        Some("complete output\n")
    );
    Ok(())
}

#[tokio::test]
async fn adopted_task_completion_preserves_open_status_snapshot() -> Result<()> {
    const OUTPUT: &str = "first line\nlast line\n";
    let tmp = tempdir()?;
    let manager = BackgroundTaskManager::with_output_dir(tmp.path().to_path_buf());
    let (finish_tx, finish_rx) = tokio::sync::oneshot::channel();
    let handle = tokio::spawn(async move {
        finish_rx.await?;
        Ok(jcode_tool_types::ToolOutput::new(OUTPUT))
    });
    let info = manager.adopt("bash", "status-snapshot", handle).await;

    // Pause a reader between open and read so an in-place rewrite always fails this test.
    let reader = std::fs::File::open(&info.status_file)?;
    let original = std::fs::read_to_string(&info.status_file)?;
    assert_eq!(
        serde_json::from_str::<TaskStatusFile>(&original)?.status,
        BackgroundTaskStatus::Running
    );
    finish_tx.send(()).unwrap();
    let finished = manager
        .wait(&info.task_id, Duration::from_secs(5), false)
        .await
        .expect("adopted task should exist");
    assert_eq!(finished.task.status, BackgroundTaskStatus::Completed);
    assert_eq!(std::fs::read_to_string(&info.output_file)?, OUTPUT);
    assert_eq!(std::io::read_to_string(reader)?, original);
    Ok(())
}

#[tokio::test]
async fn spawn_with_notify_emits_started_ui_activity() -> Result<()> {
    let tmp = tempdir()?;
    let manager = BackgroundTaskManager::with_output_dir(tmp.path().to_path_buf());
    let mut bus_rx = Bus::global().subscribe();

    let info = manager
        .spawn_with_notify(
            "bash",
            Some("checks".to_string()),
            "session-started",
            true,
            false,
            |_output_path| async move {
                sleep(Duration::from_millis(10)).await;
                Ok(TaskResult::completed(Some(0)))
            },
        )
        .await;

    for _ in 0..20 {
        let event = tokio::time::timeout(Duration::from_millis(200), bus_rx.recv())
            .await
            .map_err(|err| anyhow!("timed out waiting for UI activity event: {err}"))?
            .map_err(|err| anyhow!("bus should stay open: {err}"))?;
        if let BusEvent::UiActivity(activity) = event
            && activity.session_id.as_deref() == Some("session-started")
            && activity.message.contains(&info.task_id)
        {
            assert_eq!(activity.kind, crate::bus::UiActivityKind::Background);
            assert!(activity.message.contains("Background task started"));
            assert!(activity.message.contains("checks"));
            assert_eq!(
                activity.status_notice.as_deref(),
                Some("Background task started · checks")
            );
            return Ok(());
        }
    }

    Err(anyhow!(
        "started UI activity event for task {} not received",
        info.task_id
    ))
}

#[tokio::test]
async fn delivery_subscription_serializes_with_spawn_and_adopt_completion() -> Result<()> {
    for adopted in [false, true] {
        for _ in 0..8 {
            let tmp = tempdir()?;
            let manager = BackgroundTaskManager::with_output_dir(tmp.path().to_path_buf());
            let mut events = Bus::global().subscribe();
            let (finish_tx, finish_rx) = tokio::sync::oneshot::channel();
            let info = if adopted {
                let handle = tokio::spawn(async move {
                    finish_rx.await?;
                    Ok(jcode_tool_types::ToolOutput::new("done"))
                });
                manager
                    .adopt_with_options("bash", None, "delivery-race", false, false, handle)
                    .await
            } else {
                manager
                    .spawn_with_notify(
                        "bash",
                        None,
                        "delivery-race",
                        false,
                        false,
                        |_| async move {
                            finish_rx.await?;
                            Ok(TaskResult::completed(Some(0)))
                        },
                    )
                    .await
            };

            // Queue the subscription before allowing completion. The shared lock
            // makes this ordering deterministic, rather than relying on disk timing.
            let guard = manager.progress_updates.lock().await;
            let delivery = manager.update_delivery(&info.task_id, true, true);
            tokio::pin!(delivery);
            assert!(
                std::future::poll_fn(|cx| {
                    std::task::Poll::Ready(delivery.as_mut().poll(cx).is_pending())
                })
                .await
            );
            finish_tx.send(()).unwrap();
            tokio::task::yield_now().await;
            drop(guard);
            let updated = delivery.await?.expect("task exists");
            assert_eq!(updated.status, BackgroundTaskStatus::Running);

            tokio::time::timeout(Duration::from_secs(5), async {
                loop {
                    if let Ok(BusEvent::BackgroundTaskCompleted(event)) = events.recv().await
                        && event.task_id == info.task_id
                    {
                        assert!(
                            event.notify && event.wake,
                            "accepted subscription must wake"
                        );
                        break;
                    }
                }
            })
            .await?;

            // A late delivery or watchdog update must never resurrect Running.
            let (delivery, _) = tokio::join!(
                manager.update_delivery(&info.task_id, true, true),
                manager.arm_stall_watchdog(&info.task_id, 30),
            );
            assert_eq!(delivery?.unwrap().status, BackgroundTaskStatus::Completed);
            manager.disarm_stall_watchdog(&info.task_id).await;
            assert_eq!(
                manager.status(&info.task_id).await.unwrap().status,
                BackgroundTaskStatus::Completed
            );
        }
    }
    Ok(())
}

#[tokio::test]
async fn update_delivery_applies_to_running_task_completion() -> Result<()> {
    let tmp = tempdir()?;
    let manager = BackgroundTaskManager::with_output_dir(tmp.path().to_path_buf());

    let info = manager
        .spawn_with_notify(
            "bash",
            None,
            "session-test",
            false,
            false,
            |output_path| async move {
                sleep(Duration::from_millis(25)).await;
                tokio::fs::write(&output_path, "hello").await?;
                Ok(TaskResult::completed(Some(0)))
            },
        )
        .await;

    let updated = manager
        .update_delivery(&info.task_id, true, true)
        .await
        .map_err(|err| anyhow!("update delivery should succeed: {err}"))?
        .ok_or_else(|| anyhow!("task should exist"))?;
    assert!(updated.notify);
    assert!(updated.wake);

    for _ in 0..40 {
        let status = manager
            .status(&info.task_id)
            .await
            .ok_or_else(|| anyhow!("status should exist"))?;
        if status.status != BackgroundTaskStatus::Running {
            assert!(status.notify);
            assert!(status.wake);
            assert_eq!(status.status, BackgroundTaskStatus::Completed);
            return Ok(());
        }
        sleep(Duration::from_millis(10)).await;
    }

    Err(anyhow!("background task did not complete in time"))
}

#[tokio::test]
async fn tasks_map_prunes_entry_after_natural_completion() -> Result<()> {
    let tmp = tempdir()?;
    let manager = BackgroundTaskManager::with_output_dir(tmp.path().to_path_buf());

    let info = manager
        .spawn_with_notify(
            "bash",
            None,
            "session-prune",
            false,
            false,
            |_output_path| async move {
                sleep(Duration::from_millis(10)).await;
                Ok(TaskResult::completed(Some(0)))
            },
        )
        .await;
    assert!(
        manager.is_live_task(&info.task_id),
        "task should be live right after spawn"
    );

    for _ in 0..200 {
        let status = manager
            .status(&info.task_id)
            .await
            .ok_or_else(|| anyhow!("status should exist"))?;
        if status.status != BackgroundTaskStatus::Running && !manager.is_live_task(&info.task_id) {
            // Pruned only after the status file was finalized, so the live
            // map never claims a task whose status file is already terminal.
            let (running_count, labels, _) = manager.running_snapshot();
            assert_eq!(running_count, 0, "snapshot should not count finished tasks");
            assert!(labels.is_empty());
            return Ok(());
        }
        sleep(Duration::from_millis(10)).await;
    }

    Err(anyhow!(
        "task {} was not pruned from the live map after completion",
        info.task_id
    ))
}

fn drain_completions(
    events: &mut tokio::sync::broadcast::Receiver<BusEvent>,
    task_id: &str,
) -> Vec<BackgroundTaskCompleted> {
    let mut completions = Vec::new();
    loop {
        match events.try_recv() {
            Ok(BusEvent::BackgroundTaskCompleted(event)) if event.task_id == task_id => {
                completions.push(event)
            }
            Ok(_) | Err(tokio::sync::broadcast::error::TryRecvError::Lagged(_)) => {}
            Err(_) => return completions,
        }
    }
}

#[path = "adopted_output_tests.rs"]
mod adopted_output_tests;

mod progress;

mod recovery;

mod cancellation;

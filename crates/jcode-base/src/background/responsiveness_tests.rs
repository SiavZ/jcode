// Purpose: Check that slow output reads and termination grace periods leave unrelated sessions responsive.
// Invariants: Keep the reaped exit code through concurrent reads and check for real completion again after grace.
// Outbound module/file tree:
// crates/jcode-base/src/background/responsiveness_tests.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/background/cancellation.rs
// ├── crates/jcode-base/src/background/delivery.rs
// ├── crates/jcode-base/src/background/model.rs
// ├── crates/jcode-base/src/background/registration.rs
// ├── crates/jcode-base/src/background/status.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/platform.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [test]
// ├── external: chrono [test]
// ├── external: futures [test]
// ├── external: libc [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;
use anyhow::Result;
use tempfile::tempdir;

#[cfg(unix)]
#[test]
fn reaped_detached_exit_survives_concurrent_status_reads() -> Result<()> {
    use crate::{
        background::TaskStatusFile,
        bus::{Bus, BusEvent},
    };
    use std::{io::Write, process::Stdio, sync::Arc, time::Duration};

    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .max_blocking_threads(8)
        .build()?
        .block_on(async {
            let tmp = tempdir()?;
            let manager = Arc::new(BackgroundTaskManager::with_output_dir(tmp.path().into()));
            let info = manager.reserve_task_info();
            assert!(jcode_env::command("mkfifo").arg(&info.output_file).status()?.success());
            let mut child = jcode_env::command("/bin/sh").args(["-c", "exit 7"])
                .stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
            let result: Result<()> = async {
                let pid = child.id();
                let deadline = std::time::Instant::now() + Duration::from_secs(5);
                loop {
                    let state = jcode_env::command("ps").args(["-p", &pid.to_string(), "-o", "stat="]).output()?;
                    if String::from_utf8_lossy(&state.stdout).trim_start().starts_with('Z') {
                        break;
                    }
                    anyhow::ensure!(std::time::Instant::now() < deadline, "private child did not exit");
                    tokio::task::yield_now().await;
                }
                let running: TaskStatusFile = serde_json::from_value(serde_json::json!({
                    "task_id": info.task_id, "tool_name": "bash", "session_id": "reaped-output",
                    "status": BackgroundTaskStatus::Running, "started_at": chrono::Utc::now().to_rfc3339(),
                    "detached": true, "pid": pid, "notify": true, "wake": true,
                }))?;
                std::fs::write(&info.status_file, serde_json::to_vec_pretty(&running)?)?;
                let (release, blocked) = std::sync::mpsc::channel();
                let (entered, started) = tokio::sync::oneshot::channel();
                let output_file = info.output_file.clone();
                let writer = tokio::task::spawn_blocking(move || -> Result<()> {
                    let mut file = std::fs::OpenOptions::new().write(true).open(output_file)?;
                    let _ = entered.send(());
                    blocked.recv_timeout(Duration::from_secs(5))?;
                    file.write_all(b"first reader output without an exit marker")?;
                    Ok(())
                });
                let mut events = Bus::global().subscribe();
                let reader_manager = Arc::clone(&manager);
                let task_id = info.task_id.clone();
                let first = tokio::spawn(async move { reader_manager.status(&task_id).await });
                tokio::time::timeout(Duration::from_secs(5), started).await??;
                std::fs::remove_file(&info.output_file)?;
                std::fs::write(&info.output_file, "second reader output without an exit marker")?;
                let second = tokio::time::timeout(Duration::from_secs(1), manager.status(&info.task_id)).await;
                release.send(())?;
                writer.await??;
                let first = first.await?.unwrap();
                let second = second?.unwrap();
                let saved: TaskStatusFile = serde_json::from_slice(&std::fs::read(&info.status_file)?)?;
                assert_eq!(second.exit_code, Some(7), "concurrent reader lost the reaped exit code");
                assert_eq!(first.exit_code, Some(7));
                assert_eq!(saved.exit_code, Some(7));
                let completions: Vec<_> = std::iter::from_fn(|| events.try_recv().ok())
                    .filter_map(|event| match event {
                        BusEvent::BackgroundTaskCompleted(c) if c.task_id == info.task_id => Some(c),
                        _ => None,
                    }).collect();
                assert_eq!(completions.len(), 1);
                assert_eq!(completions[0].exit_code, Some(7));
                Ok(())
            }.await;
            if let Err(error) = child.wait() {
                assert_eq!(error.raw_os_error(), Some(libc::ECHILD));
            }
            result
        })
}

#[cfg(unix)]
fn check_status_output_read_keeps_other_tasks_responsive(detached: bool) -> Result<()> {
    use crate::{
        background::{TaskResult, TaskStatusFile},
        bus::{Bus, BusEvent},
    };
    use std::{io::Write, sync::Arc, time::Duration};

    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .max_blocking_threads(8)
        .build()?
        .block_on(async {
            for change in ["delivery", "terminal", "replacement", "removed"] {
                let tmp = tempdir()?;
                let manager = Arc::new(BackgroundTaskManager::with_output_dir(tmp.path().into()));
                // This simulates a resumed session: earlier orphans are queued
                // durably for resume instead of being published to the live bus.
                manager.reconcile_orphaned_tasks_once().await;
                let info = manager.reserve_task_info();
                let running: TaskStatusFile = serde_json::from_value(serde_json::json!({
                    "task_id": info.task_id, "tool_name": "bash", "session_id": "slow-output",
                    "status": BackgroundTaskStatus::Running, "started_at": chrono::Utc::now().to_rfc3339(),
                    "detached": detached, "pid": if detached { Some(100_000_000) } else { None },
                    "owner_pid": std::process::id(), "owner_instance": "previous-process-image",
                    "notify": false, "wake": false,
                }))?;
                assert!(!crate::platform::is_process_running(100_000_000));
                std::fs::write(&info.status_file, serde_json::to_vec_pretty(&running)?)?;
                assert!(jcode_env::command("mkfifo").arg(&info.output_file).status()?.success());
                let other = manager.spawn_with_notify("bash", None, "other-session", false, false, |_| async {
                    std::future::pending::<()>().await;
                    Ok(TaskResult::completed(Some(0)))
                }).await;
                let output = format!("slow output\n{}0 ---\n", crate::background::model::EXIT_MARKER_PREFIX);
                let (release, blocked) = std::sync::mpsc::channel();
                let (entered, started) = tokio::sync::oneshot::channel();
                let output_file = info.output_file.clone();
                let bytes = output.clone();
                let writer = tokio::task::spawn_blocking(move || -> Result<()> {
                    let mut file = std::fs::OpenOptions::new().write(true).open(output_file)?;
                    let _ = entered.send(());
                    blocked.recv_timeout(Duration::from_secs(5))?;
                    file.write_all(bytes.as_bytes())?;
                    Ok(())
                });
                let reader_manager = Arc::clone(&manager);
                let task_id = info.task_id.clone();
                let reader = tokio::spawn(async move { reader_manager.status(&task_id).await });
                tokio::time::timeout(Duration::from_secs(5), started).await??;
                let mut events = Bus::global().subscribe();
                let responsive = tokio::time::timeout(Duration::from_secs(1), async {
                    anyhow::ensure!(manager.status(&other.task_id).await.is_some(), "other status missing");
                    anyhow::ensure!(manager.update_delivery(&info.task_id, true, true).await?.is_some(), "delivery update refused");
                    let registered = manager.spawn_with_notify("bash", None, "new-session", false, false, |_| async {
                        std::future::pending::<()>().await;
                        Ok(TaskResult::completed(Some(0)))
                    }).await;
                    anyhow::ensure!(manager.cancel(&registered.task_id).await?, "new task did not register");
                    Ok::<_, anyhow::Error>(())
                }).await;
                let mut before = None;
                if matches!(responsive, Ok(Ok(()))) && change != "delivery" {
                    let _guard = manager.progress_updates.lock().await;
                    if change == "removed" {
                        std::fs::remove_file(&info.status_file)?;
                    } else {
                        let mut latest: TaskStatusFile = serde_json::from_slice(&std::fs::read(&info.status_file)?)?;
                        if change == "terminal" {
                            latest.status = BackgroundTaskStatus::Completed;
                            latest.exit_code = Some(77);
                            latest.completed_at = Some(chrono::Utc::now().to_rfc3339());
                        } else {
                            latest.owner_instance = Some(crate::background::model::process_instance_token().into());
                            latest.pid = Some(std::process::id());
                        }
                        std::fs::write(&info.status_file, serde_json::to_vec_pretty(&latest)?)?;
                        before = Some(std::fs::read(&info.status_file)?);
                    }
                }
                release.send(())?;
                writer.await??;
                let observed = reader.await?.unwrap();
                anyhow::ensure!(manager.cancel(&other.task_id).await?, "other live task could not finish");
                anyhow::ensure!(responsive.is_ok(), "slow output read blocked another session's status/registration");
                responsive??;
                if change == "removed" {
                    assert!(!info.status_file.exists(), "stale output read recreated a deleted task");
                } else if let Some(before) = before {
                    assert_eq!(std::fs::read(&info.status_file)?, before, "stale output read overwrote a newer result or owner");
                } else {
                    let saved: TaskStatusFile = serde_json::from_slice(&std::fs::read(&info.status_file)?)?;
                    assert_eq!(observed.status, saved.status);
                    assert_ne!(saved.status, BackgroundTaskStatus::Running);
                    assert_eq!(saved.exit_code, detached.then_some(0));
                    assert!(saved.notify && saved.wake, "output read lost newer delivery flags");
                }
                let completions: Vec<_> = std::iter::from_fn(|| events.try_recv().ok())
                    .filter_map(|event| match event {
                        BusEvent::BackgroundTaskCompleted(c) if c.task_id == info.task_id => Some(c),
                        _ => None,
                    }).collect();
                if change == "delivery" {
                    assert_eq!(completions.len(), 1, "completion must have exactly one publisher");
                    // An orphan's preview is its transport failure, not the partial output.
                    let preview = if detached {
                        output.as_str()
                    } else {
                        "Task orphaned: the owning server process exited (reloaded or crashed) before the task finished"
                    };
                    assert_eq!(completions[0].output_preview, preview);
                    assert!(completions[0].notify && completions[0].wake);
                } else {
                    assert!(completions.is_empty(), "stale output read published a completion");
                }
            }
            Ok::<_, anyhow::Error>(())
        })
}

#[cfg(unix)]
#[test]
fn detached_status_output_read_keeps_other_tasks_responsive() -> Result<()> {
    check_status_output_read_keeps_other_tasks_responsive(true)
}

#[cfg(unix)]
#[test]
fn orphan_status_output_read_keeps_other_tasks_responsive() -> Result<()> {
    check_status_output_read_keeps_other_tasks_responsive(false)
}

#[cfg(unix)]
#[tokio::test]
async fn detached_cancel_grace_keeps_other_sessions_responsive_and_rechecks_status() -> Result<()> {
    use crate::background::{TaskResult, TaskStatusFile};
    use std::{os::unix::process::CommandExt, process::Stdio, time::Duration};

    for outcome in ["cancelled", "completed", "replacement"] {
        let tmp = tempdir()?;
        let manager = BackgroundTaskManager::with_output_dir(tmp.path().into());
        let ready = tmp.path().join("ready");
        let terminated = tmp.path().join("term");
        let mut command = jcode_env::command("/bin/sh");
        command
            .args(["-c", "trap 'printf term > \"$1\"' TERM; printf ready > \"$2\"; while :; do read -r line || :; done", "cancel-test"])
            .args([&terminated, &ready])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0);
        let mut child = tokio::process::Command::from(command)
            .kill_on_drop(true)
            .spawn()?;
        let result: Result<()> = async {
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            while !ready.exists() {
                anyhow::ensure!(std::time::Instant::now() < deadline, "private child did not start");
                tokio::task::yield_now().await;
            }
            let info = manager.reserve_task_info();
            let running: TaskStatusFile = serde_json::from_value(serde_json::json!({
                "task_id": info.task_id, "tool_name": "bash", "session_id": "detached-cancel",
                "status": BackgroundTaskStatus::Running, "started_at": chrono::Utc::now().to_rfc3339(),
                "detached": true, "pid": child.id().unwrap(), "notify": false, "wake": false,
            }))?;
            std::fs::write(&info.status_file, serde_json::to_vec_pretty(&running)?)?;
            let other = manager.spawn_with_notify("bash", None, "other-session", false, false, |_| async {
                std::future::pending::<()>().await;
                Ok(TaskResult::completed(Some(0)))
            }).await;
            let mut cancellation = Box::pin(manager.cancel_with_grace(&info.task_id, Duration::from_secs(30)));
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            while !terminated.exists() {
                anyhow::ensure!(futures::poll!(&mut cancellation).is_pending(), "cancellation skipped grace");
                anyhow::ensure!(std::time::Instant::now() < deadline, "private child did not receive TERM");
                tokio::task::yield_now().await;
            }
            let responsive = tokio::time::timeout(Duration::from_secs(1), async {
                anyhow::ensure!(manager.status(&other.task_id).await.is_some(), "other session status missing");
                anyhow::ensure!(manager.update_delivery(&info.task_id, true, true).await?.is_some(), "delivery update refused");
                let registered = manager.spawn_with_notify("bash", None, "new-session", false, false, |_| async {
                    std::future::pending::<()>().await;
                    Ok(TaskResult::completed(Some(0)))
                }).await;
                anyhow::ensure!(manager.cancel(&registered.task_id).await?, "new task did not register");
                Ok::<_, anyhow::Error>(())
            }).await;
            anyhow::ensure!(responsive.is_ok(), "detached grace blocked another session's status/registration");
            responsive??;
            let mut latest = manager.status(&info.task_id).await.unwrap();
            if outcome == "completed" {
                latest.status = BackgroundTaskStatus::Completed;
                latest.exit_code = Some(0);
                latest.completed_at = Some(chrono::Utc::now().to_rfc3339());
            } else if outcome == "replacement" {
                latest.owner_instance = Some("replacement-owner".into());
            }
            let guard = manager.progress_updates.lock().await;
            manager.write_status_file(&info.status_file, &latest).await;
            drop(guard);
            let before = std::fs::read(&info.status_file)?;
            tokio::time::pause();
            tokio::time::advance(Duration::from_secs(30)).await;
            let cancelled = cancellation.await?;
            tokio::time::resume();
            let after: TaskStatusFile = serde_json::from_slice(&std::fs::read(&info.status_file)?)?;
            if outcome == "cancelled" {
                anyhow::ensure!(cancelled && after.status == BackgroundTaskStatus::Failed, "running task was not cancelled");
                anyhow::ensure!(after.notify && after.wake, "cancellation overwrote delivery changes during grace");
            } else {
                anyhow::ensure!(!cancelled, "cancellation claimed a finished or replaced task");
                anyhow::ensure!(std::fs::read(&info.status_file)? == before, "cancellation overwrote a newer result or owner");
                anyhow::ensure!(child.try_wait()?.is_none(), "cancellation killed a finished or replaced task's process");
            }
            anyhow::ensure!(manager.cancel(&other.task_id).await?, "other live task could not finish");
            Ok(())
        }.await;
        if child.try_wait()?.is_none() {
            child.kill().await?;
        }
        child.wait().await?;
        result?;
    }
    Ok(())
}

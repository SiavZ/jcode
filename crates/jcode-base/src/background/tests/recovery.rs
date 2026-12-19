// Purpose: Simulate process replacement, orphan discovery, reload aborts and repeated status sweeps.
// Invariants: Only proven orphans fail and startup completions remain available exactly once to the owning session.
// Outbound module/file tree:
// crates/jcode-base/src/background/tests/recovery.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/background/adoption.rs
// ├── crates/jcode-base/src/background/cancellation.rs
// ├── crates/jcode-base/src/background/model.rs
// ├── crates/jcode-base/src/background/registration.rs
// ├── crates/jcode-base/src/background/reload.rs
// ├── crates/jcode-base/src/background/status.rs
// ├── crates/jcode-base/src/background/tests.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tool-types/src/lib.rs
// ├── external: anyhow [test]
// ├── external: chrono [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

fn running_status_fixture(task_id: &str, session_id: &str) -> TaskStatusFile {
    TaskStatusFile {
        task_id: task_id.to_string(),
        tool_name: "swarm".to_string(),
        display_name: None,
        session_id: session_id.to_string(),
        status: BackgroundTaskStatus::Running,
        exit_code: None,
        error: None,
        started_at: Utc::now().to_rfc3339(),
        completed_at: None,
        duration_secs: None,
        pid: None,
        owner_pid: None,
        owner_instance: None,
        detached: false,
        notify: false,
        wake: false,
        progress: None,
        event_history: Vec::new(),
        stall_wake_seconds: None,
    }
}

async fn write_status_fixture(manager: &BackgroundTaskManager, status: &TaskStatusFile) {
    let path = manager.status_path_for(&status.task_id);
    let json = serde_json::to_string_pretty(status).expect("serialize status fixture");
    tokio::fs::write(&path, json).await.expect("write fixture");
}

#[tokio::test]
async fn reconcile_marks_orphan_from_reloaded_process_failed() -> Result<()> {
    let tmp = tempdir()?;
    let manager = BackgroundTaskManager::with_output_dir(tmp.path().to_path_buf());

    // Same PID, different instance token: exactly what an exec-based server
    // reload leaves behind.
    let mut orphan = running_status_fixture("orphan1aaaa", "session-orphan");
    orphan.owner_pid = Some(std::process::id());
    orphan.owner_instance = Some("previous-process-image".to_string());
    write_status_fixture(&manager, &orphan).await;

    let reconciled = manager.reconcile_orphaned_tasks().await;
    assert_eq!(reconciled, 1);

    let status = manager
        .status("orphan1aaaa")
        .await
        .ok_or_else(|| anyhow!("status should exist"))?;
    assert_eq!(status.status, BackgroundTaskStatus::Failed);
    let error = status.error.unwrap_or_default();
    assert!(
        error.contains("orphaned") && error.contains("reloaded"),
        "error should explain the reload orphaning, got: {error}"
    );
    assert!(status.completed_at.is_some());
    Ok(())
}

fn reload_orphan_fixture(task_id: &str, session_id: &str) -> TaskStatusFile {
    let mut orphan = running_status_fixture(task_id, session_id);
    orphan.owner_pid = Some(std::process::id());
    orphan.owner_instance = Some("previous-process-image".to_string());
    orphan.notify = true;
    orphan.wake = true;
    orphan
}

#[tokio::test]
async fn orphan_reconciled_after_restart_yields_one_failed_completion() -> Result<()> {
    let tmp = tempdir()?;
    let manager = BackgroundTaskManager::with_output_dir(tmp.path().to_path_buf());
    let session = "session-orphan-once";
    write_status_fixture(&manager, &reload_orphan_fixture("orphan5eeee", session)).await;
    let mut events = Bus::global().subscribe();

    assert_eq!(manager.reconcile_orphaned_tasks_once().await, 1);
    // Later reads and sweeps find it settled and add nothing.
    assert_eq!(manager.reconcile_orphaned_tasks().await, 0);
    manager.list().await;
    manager.status("orphan5eeee").await;

    let pending = manager.take_reload_pending_completions(session).await;
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].task_id, "orphan5eeee");
    assert_eq!(pending[0].status, BackgroundTaskStatus::Failed);
    assert!(pending[0].wake && pending[0].notify);
    assert!(pending[0].output_preview.contains("orphaned"));
    assert!(
        manager
            .take_reload_pending_completions(session)
            .await
            .is_empty()
    );
    // Delivery is the resume's republish, not a startup event nobody receives.
    while let Ok(event) = events.try_recv() {
        if let BusEvent::BackgroundTaskCompleted(event) = event {
            assert_ne!(event.task_id, "orphan5eeee");
        }
    }
    Ok(())
}

#[tokio::test]
async fn resume_before_startup_sweep_still_gets_orphan_completion() -> Result<()> {
    let tmp = tempdir()?;
    let manager = BackgroundTaskManager::with_output_dir(tmp.path().to_path_buf());
    let session = "session-orphan-early-resume";
    write_status_fixture(&manager, &reload_orphan_fixture("orphan6ffff", session)).await;

    let pending = manager.take_reload_pending_completions(session).await;
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].status, BackgroundTaskStatus::Failed);
    assert_eq!(manager.reconcile_orphaned_tasks_once().await, 1);
    assert!(
        manager
            .take_reload_pending_completions(session)
            .await
            .is_empty()
    );
    Ok(())
}

#[tokio::test]
async fn orphan_found_after_startup_sweep_is_published_not_queued() -> Result<()> {
    let tmp = tempdir()?;
    let manager = BackgroundTaskManager::with_output_dir(tmp.path().to_path_buf());
    let session = "session-orphan-late";
    assert_eq!(manager.reconcile_orphaned_tasks_once().await, 0);
    let mut events = Bus::global().subscribe();

    // Its owner dies after this process started: it belongs to no startup sweep.
    let mut child = jcode_env::command("true")
        .spawn()
        .map_err(|err| anyhow!("spawn child: {err}"))?;
    let dead_pid = child.id();
    child.wait().map_err(|err| anyhow!("wait child: {err}"))?;
    let mut orphan = reload_orphan_fixture("orphan7aaaa", session);
    orphan.owner_pid = Some(dead_pid);
    write_status_fixture(&manager, &orphan).await;

    manager.status("orphan7aaaa").await;
    manager.list().await;

    let mut published = 0;
    while let Ok(event) = events.try_recv() {
        if let BusEvent::BackgroundTaskCompleted(event) = event
            && event.task_id == "orphan7aaaa"
        {
            assert_eq!(event.status, BackgroundTaskStatus::Failed);
            published += 1;
        }
    }
    assert_eq!(published, 1);
    assert!(
        manager
            .take_reload_pending_completions(session)
            .await
            .is_empty()
    );
    Ok(())
}

#[tokio::test]
async fn reconcile_marks_orphan_from_dead_process_failed() -> Result<()> {
    let tmp = tempdir()?;
    let manager = BackgroundTaskManager::with_output_dir(tmp.path().to_path_buf());

    // A child process that has already exited and been reaped gives us a PID
    // that is provably not running.
    let mut child = jcode_env::command("true")
        .spawn()
        .map_err(|err| anyhow!("spawn child: {err}"))?;
    let dead_pid = child.id();
    child.wait().map_err(|err| anyhow!("wait child: {err}"))?;

    let mut orphan = running_status_fixture("orphan2bbbb", "session-orphan-dead");
    orphan.owner_pid = Some(dead_pid);
    orphan.owner_instance = Some("some-dead-instance".to_string());
    write_status_fixture(&manager, &orphan).await;

    let reconciled = manager.reconcile_orphaned_tasks().await;
    assert_eq!(reconciled, 1);
    let status = manager
        .status("orphan2bbbb")
        .await
        .ok_or_else(|| anyhow!("status should exist"))?;
    assert_eq!(status.status, BackgroundTaskStatus::Failed);
    Ok(())
}

#[tokio::test]
async fn reconcile_leaves_non_orphans_alone() -> Result<()> {
    let tmp = tempdir()?;
    let manager = BackgroundTaskManager::with_output_dir(tmp.path().to_path_buf());

    // Owned by this exact process image: could still be bootstrapping.
    let mut own = running_status_fixture("keep1aaaa", "session-keep");
    own.owner_pid = Some(std::process::id());
    own.owner_instance = Some(model::process_instance_token().to_string());
    write_status_fixture(&manager, &own).await;

    // Legacy file without owner metadata: no safe liveness signal, leave it.
    let legacy = running_status_fixture("keep2bbbb", "session-keep");
    write_status_fixture(&manager, &legacy).await;

    // Owned by a live foreign process (PID 1 is always alive on Unix).
    let mut foreign = running_status_fixture("keep3cccc", "session-keep");
    foreign.owner_pid = Some(1);
    foreign.owner_instance = Some("init-instance".to_string());
    write_status_fixture(&manager, &foreign).await;

    // Detached with a live pid: reconciled by the detached path, not this one.
    let mut detached = running_status_fixture("keep4dddd", "session-keep");
    detached.detached = true;
    detached.pid = Some(std::process::id());
    write_status_fixture(&manager, &detached).await;

    let reconciled = manager.reconcile_orphaned_tasks().await;
    assert_eq!(reconciled, 0);

    for task_id in ["keep1aaaa", "keep2bbbb", "keep3cccc", "keep4dddd"] {
        let status = manager
            .status(task_id)
            .await
            .ok_or_else(|| anyhow!("status for {task_id} should exist"))?;
        assert_eq!(
            status.status,
            BackgroundTaskStatus::Running,
            "{task_id} should not be reconciled"
        );
    }
    Ok(())
}

#[tokio::test]
async fn status_read_self_heals_orphaned_task() -> Result<()> {
    let tmp = tempdir()?;
    let manager = BackgroundTaskManager::with_output_dir(tmp.path().to_path_buf());

    let mut orphan = running_status_fixture("orphan3cccc", "session-orphan-read");
    orphan.owner_pid = Some(std::process::id());
    orphan.owner_instance = Some("previous-process-image".to_string());
    write_status_fixture(&manager, &orphan).await;

    // A plain status read (used by bg status / bg wait) heals the phantom
    // without waiting for the startup sweep.
    let status = manager
        .status("orphan3cccc")
        .await
        .ok_or_else(|| anyhow!("status should exist"))?;
    assert_eq!(status.status, BackgroundTaskStatus::Failed);

    // And wait() returns immediately instead of blocking to timeout.
    let wait_result = manager
        .wait("orphan3cccc", Duration::from_secs(5), false)
        .await
        .ok_or_else(|| anyhow!("wait should find the task"))?;
    assert_eq!(
        wait_result.reason,
        BackgroundTaskWaitReason::AlreadyFinished
    );
    Ok(())
}

#[tokio::test]
async fn abort_live_tasks_for_reload_finalizes_running_tasks() -> Result<()> {
    let tmp = tempdir()?;
    let manager = BackgroundTaskManager::with_output_dir(tmp.path().to_path_buf());

    // A long-running task that would otherwise vanish across an exec reload.
    let info = manager
        .spawn_with_notify(
            "selfdev-build",
            Some("selfdev build".to_string()),
            "session-reload-abort",
            false,
            false,
            |_output_path| async move {
                sleep(Duration::from_secs(60)).await;
                Ok(TaskResult::completed(Some(0)))
            },
        )
        .await;
    assert!(manager.is_live_task(&info.task_id));

    let aborted = manager.abort_live_tasks_for_reload().await;
    assert_eq!(aborted, 1);
    assert!(
        !manager.is_live_task(&info.task_id),
        "live map should be drained"
    );

    let status = manager
        .status(&info.task_id)
        .await
        .ok_or_else(|| anyhow!("status should exist"))?;
    assert_eq!(status.status, BackgroundTaskStatus::Failed);
    let error = status.error.unwrap_or_default();
    assert!(
        error.contains("Interrupted by server reload"),
        "error should explain the reload interruption, got: {error}"
    );
    assert!(status.completed_at.is_some());

    // Idempotent: a second sweep finds nothing.
    assert_eq!(manager.abort_live_tasks_for_reload().await, 0);
    Ok(())
}

#[tokio::test]
async fn abort_live_tasks_for_reload_keeps_naturally_finished_status() -> Result<()> {
    let tmp = tempdir()?;
    let manager = BackgroundTaskManager::with_output_dir(tmp.path().to_path_buf());

    let info = manager
        .spawn_with_notify(
            "bash",
            None,
            "session-reload-finished",
            false,
            false,
            |_output_path| async move { Ok(TaskResult::completed(Some(0))) },
        )
        .await;

    // Let the task finish and write its terminal status.
    for _ in 0..200 {
        let status = manager
            .status(&info.task_id)
            .await
            .ok_or_else(|| anyhow!("status should exist"))?;
        if status.status != BackgroundTaskStatus::Running {
            break;
        }
        sleep(Duration::from_millis(10)).await;
    }

    assert_eq!(
        manager.abort_live_tasks_for_reload().await,
        0,
        "a naturally completed task should not be counted as finalized"
    );

    let status = manager
        .status(&info.task_id)
        .await
        .ok_or_else(|| anyhow!("status should exist"))?;
    assert_eq!(
        status.status,
        BackgroundTaskStatus::Completed,
        "a task that finished before the sweep must keep its real status"
    );
    Ok(())
}

#[tokio::test]
async fn sweep_counts_tasks_and_skips_settled_files() -> Result<()> {
    let tmp = tempdir()?;
    let manager = BackgroundTaskManager::with_output_dir(tmp.path().to_path_buf());
    assert_eq!(manager.sweep().await, 0);

    let handle = tokio::spawn(async move {
        std::future::pending::<()>().await;
        Ok(jcode_tool_types::ToolOutput::new("unreachable"))
    });
    let info = manager.adopt("bash", "session-count", handle).await;
    // Output files and unrelated files in the directory are not tasks.
    std::fs::write(tmp.path().join("notes.txt"), "x")?;

    assert_eq!(manager.sweep().await, manager.list().await.len());
    assert_eq!(manager.sweep().await, 1);
    // A running task is re-examined on every pass.
    assert!(manager.settled.lock().await.is_empty());

    manager.cancel(&info.task_id).await?;
    assert_eq!(manager.sweep().await, 1);
    assert_eq!(
        manager.settled.lock().await.len(),
        1,
        "a finished task must not be read again"
    );

    // Cleaned-up files leave the cache instead of growing it forever.
    std::fs::remove_file(&info.status_file)?;
    assert_eq!(manager.sweep().await, 0);
    assert!(manager.settled.lock().await.is_empty());
    Ok(())
}

// Purpose: Exercise persistence and session-specific draining of reload notifications.
// Invariants: Distinguish absent files from corruption, preserve other sessions and retain the newest entries at capacity.
// Outbound module/file tree:
// crates/jcode-base/src/background/reload/tests.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/background/reload.rs
// ├── crates/jcode-base/src/background/status.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

fn completion(session_id: &str) -> BackgroundTaskCompleted {
    BackgroundTaskCompleted {
        task_id: format!("task-{session_id}"),
        tool_name: "bash".into(),
        display_name: None,
        session_id: session_id.into(),
        status: BackgroundTaskStatus::Failed,
        exit_code: None,
        output_preview: "Interrupted".into(),
        output_file: PathBuf::from("task.output"),
        duration_secs: 1.0,
        notify: true,
        wake: false,
    }
}

#[tokio::test]
async fn corrupt_reload_completions_are_preserved_for_recovery() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let manager = BackgroundTaskManager::with_output_dir(dir.path().into());
    let path = dir.path().join("reload-pending-completions.json");
    tokio::fs::write(&path, b"{not valid json").await?;
    assert!(read_pending_completions(&path).await.is_err());
    assert!(
        manager
            .take_reload_pending_completions("one")
            .await
            .is_empty()
    );
    assert_eq!(tokio::fs::read(&path).await?, b"{not valid json");
    Ok(())
}

#[tokio::test]
async fn reload_completion_reads_distinguish_absent_and_unreadable_files() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("pending.json");
    assert!(read_pending_completions(&path).await?.is_empty());
    tokio::fs::create_dir(&path).await?;
    assert!(read_pending_completions(&path).await.is_err());
    Ok(())
}

#[tokio::test]
async fn draining_reload_completions_preserves_other_sessions() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let manager = BackgroundTaskManager::with_output_dir(dir.path().into());
    let path = dir.path().join("reload-pending-completions.json");
    crate::storage::write_json(&path, &vec![completion("one"), completion("two")])?;
    assert!(
        manager
            .take_reload_pending_completions("unknown")
            .await
            .is_empty()
    );
    assert_eq!(read_pending_completions(&path).await?.len(), 2);
    let matched = manager.take_reload_pending_completions("one").await;
    assert_eq!(matched.len(), 1);
    assert_eq!(matched[0].session_id, "one");
    let remaining = read_pending_completions(&path).await?;
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].session_id, "two");
    assert_eq!(
        manager.take_reload_pending_completions("two").await.len(),
        1
    );
    assert!(!path.exists());
    Ok(())
}

#[tokio::test]
async fn pending_completions_keep_only_the_newest_entries() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let manager = BackgroundTaskManager::with_output_dir(dir.path().into());
    let path = dir.path().join("reload-pending-completions.json");
    let all: Vec<_> = (0..PENDING_COMPLETIONS_CAP + 3)
        .map(|n| completion(&format!("s{n}")))
        .collect();
    manager.append_pending_completions(all[..10].to_vec()).await;
    manager.append_pending_completions(all[10..].to_vec()).await;
    let kept = read_pending_completions(&path).await?;
    assert_eq!(kept.len(), PENDING_COMPLETIONS_CAP);
    assert_eq!(kept[0].session_id, "s3", "the three oldest are dropped");
    assert_eq!(
        kept.last().unwrap().session_id,
        all.last().unwrap().session_id
    );
    Ok(())
}

/// The next daemon wakes the session for a task that ends while this one waits
/// for it to end. A wake from this one as well would start a second turn.
#[tokio::test]
async fn a_task_that_ends_while_the_reload_waits_is_recorded_at_once() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let manager = BackgroundTaskManager::with_output_dir(dir.path().into());
    let path = dir.path().join("reload-pending-completions.json");
    let mut events = Bus::global().subscribe();
    let spawn = async |ended: tokio::sync::oneshot::Receiver<()>| {
        let wait = |_| async move {
            ended.await?;
            Ok(crate::background::TaskResult::completed(Some(0)))
        };
        let spawned = manager.spawn_with_notify("bash", None, "grace", true, true, wait);
        spawned.await.task_id
    };
    let (end_first, first_ended) = tokio::sync::oneshot::channel();
    let (end_second, second_ended) = tokio::sync::oneshot::channel();
    let (first, second) = (spawn(first_ended).await, spawn(second_ended).await);
    let reload = manager.abort_live_tasks_for_reload_with_grace(Duration::from_secs(60));
    let ends = async {
        // The reload has started to wait by now: it is polled first.
        end_first.send(()).unwrap();
        while read_pending_completions(&path).await.unwrap().is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let live = manager.is_live_task(&second);
        assert!(manager.leave_wake_to_reload(&first));
        // One before its record is written, one after.
        assert!(manager.set_wake_after_reload(&first, false).await);
        assert!(manager.set_wake_after_reload(&second, false).await);
        end_second.send(()).unwrap();
        live
    };
    let (finalized, waited) = tokio::join!(biased; reload, ends);
    assert_eq!(finalized, 0, "both ended by themselves");
    assert!(waited, "a kill during the rest of the wait keeps the first");
    let recorded = read_pending_completions(&path).await?;
    let recorded: Vec<_> = recorded.iter().map(|t| (&t.task_id, t.wake)).collect();
    assert_eq!(recorded, [(&first, false), (&second, false)]);
    assert!(manager.set_wake_after_reload(&second, true).await);
    let recorded = read_pending_completions(&path).await?;
    let recorded: Vec<_> = recorded.iter().map(|t| (&t.task_id, t.wake)).collect();
    assert_eq!(recorded, [(&first, false), (&second, true)]);
    let mut shown = Vec::new();
    while let Ok(event) = events.try_recv() {
        if let BusEvent::BackgroundTaskCompleted(task) = event
            && task.session_id == "grace"
        {
            shown.push((task.task_id, task.wake));
        }
    }
    assert_eq!(shown, [(first, true), (second, true)]);
    Ok(())
}

/// The record cannot take two tasks. A daemon that left the wake of one to the
/// record gets that one back. It woke for the other itself.
#[tokio::test]
async fn only_a_wake_that_was_left_to_the_reload_comes_back() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let manager = BackgroundTaskManager::with_output_dir(dir.path().into());
    std::fs::create_dir(dir.path().join("reload-pending-completions.json"))?;
    let mut events = Bus::global().subscribe();
    let (end, _) = tokio::sync::broadcast::channel::<()>(1);
    let spawn = async || {
        let mut ended = end.subscribe();
        let wait = |_| async move {
            ended.recv().await?;
            Ok(crate::background::TaskResult::completed(Some(0)))
        };
        let spawned = manager.spawn_with_notify("bash", None, "refused", true, true, wait);
        spawned.await.task_id
    };
    let (left, own) = (spawn().await, spawn().await);
    let reload = manager.abort_live_tasks_for_reload_with_grace(Duration::from_secs(60));
    let ends = async {
        assert!(manager.leave_wake_to_reload(&left));
        end.send(()).unwrap();
    };
    tokio::join!(biased; reload, ends);
    let mut told = Vec::new();
    while let Ok(event) = events.try_recv() {
        if let BusEvent::BackgroundTaskCompleted(task) = event
            && task.session_id == "refused"
        {
            told.push(task.task_id);
        }
    }
    let times = |id: &String| told.iter().filter(|told| *told == id).count();
    assert_eq!((times(&left), times(&own)), (2, 1));
    assert!(
        !manager.leave_wake_to_reload(&left),
        "this daemon wakes now"
    );
    Ok(())
}

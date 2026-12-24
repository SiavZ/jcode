//! Purpose: Test stale queue managers, process writers and legacy entry migration.
//! Invariants: Busy writers retry explicitly and accepted mutations are never overwritten.
//! Outbound module/file tree:
//! crates/jcode-app-core/src/ambient/queue_transaction_tests.rs
//! ├── crates/jcode-app-core/src/ambient.rs
//! ├── crates/jcode-app-core/src/ambient/persistence.rs
//! ├── crates/jcode-base/src/storage.rs
//! ├── external: chrono [test]
//! ├── external: serde_json [test]
//! ├── external: std [test]
//! └── external: tempfile [test]
use super::*;
use crate::ambient::{AmbientManager, Priority, ScheduleRequest, ScheduleTarget};

struct HomeGuard(Option<std::ffi::OsString>);
impl Drop for HomeGuard {
    fn drop(&mut self) {
        if let Some(old) = self.0.take() {
            crate::env::set_var("JCODE_HOME", old);
        } else {
            crate::env::remove_var("JCODE_HOME");
        }
    }
}

fn request(name: &str, due: bool) -> ScheduleRequest {
    ScheduleRequest {
        wake_in_minutes: None,
        wake_at: Some(Utc::now() + chrono::Duration::seconds(if due { -1 } else { 3600 })),
        context: name.into(),
        priority: Priority::Normal,
        target: ScheduleTarget::Session {
            session_id: name.into(),
        },
        created_by_session: name.into(),
        working_dir: None,
        task_description: None,
        relevant_files: vec![],
        git_branch: None,
        additional_context: None,
    }
}

#[test]
fn scheduled_queue_stale_managers_preserve_add_remove_and_claim() {
    let _guard = crate::storage::lock_test_env();
    let dir = tempfile::tempdir().unwrap();
    let _home = HomeGuard(jcode_env::var_os("JCODE_HOME"));
    crate::env::set_var("JCODE_HOME", dir.path());
    let mut first = AmbientManager::new().unwrap();
    let mut second = AmbientManager::new().unwrap();
    let a = first.schedule(request("a", true)).unwrap();
    let b = second.schedule(request("b", true)).unwrap();
    assert_eq!(AmbientManager::new().unwrap().queue().len(), 2);
    first.cancel_schedule(&a).unwrap();
    assert_eq!(AmbientManager::new().unwrap().queue().items()[0].id, b);
    assert!(second.cancel_schedule(&a).unwrap().is_none());
    let claimed = first.take_ready_direct_items();
    assert_eq!(claimed.len(), 1);
    assert_eq!(claimed[0].id, b);
    assert!(second.take_ready_items().is_empty());
    second.schedule(request("later", false)).unwrap();
    assert_eq!(AmbientManager::new().unwrap().queue().len(), 1);
    assert!(first.take_ready_direct_items().is_empty());
}

#[test]
fn scheduled_queue_cross_process_writer() {
    let Some(dir) = jcode_env::var_os("JCODE_QUEUE_TEST_CHILD_DIR") else {
        return;
    };
    let dir = PathBuf::from(dir);
    let id = jcode_env::var("JCODE_QUEUE_TEST_CHILD_ID").unwrap();
    let mut queue = ScheduledQueue::load(dir.join("queue.json"));
    std::fs::write(dir.join(format!("ready-{id}")), "ready").unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !dir.join("go").exists() {
        assert!(
            std::time::Instant::now() < deadline,
            "parent barrier timed out"
        );
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    let item = AmbientManager::scheduled_item(request(&id, false));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while let Err(error) = queue.try_push(item.clone()) {
        assert!(std::time::Instant::now() < deadline, "{error:#}");
        std::thread::yield_now();
    }
}

#[test]
fn scheduled_queue_cross_process_adds_are_not_lost() {
    let dir = tempfile::tempdir().unwrap();
    let mut children: Vec<_> = (0..4).map(|id| {
        jcode_env::command(std::env::current_exe().unwrap())
            .args(["--exact", "ambient::persistence::queue_transaction_tests::scheduled_queue_cross_process_writer", "--nocapture"])
            .env("JCODE_QUEUE_TEST_CHILD_DIR", dir.path())
            .env("JCODE_QUEUE_TEST_CHILD_ID", id.to_string())
            .spawn().unwrap()
    }).collect();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !(0..4).all(|id| dir.path().join(format!("ready-{id}")).exists()) {
        if std::time::Instant::now() >= deadline {
            for child in &mut children {
                let _ = child.kill();
                let _ = child.wait();
            }
            panic!("child snapshot barrier timed out");
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    std::fs::write(dir.path().join("go"), "go").unwrap();
    for mut child in children {
        assert!(child.wait().unwrap().success());
    }
    let queue = ScheduledQueue::load(dir.path().join("queue.json"));
    assert_eq!(queue.len(), 4);
    let owners: std::collections::HashSet<_> = queue
        .items()
        .iter()
        .map(|item| &item.created_by_session)
        .collect();
    assert_eq!(owners.len(), 4);
}

#[test]
fn scheduled_queue_failed_transaction_preserves_disk_and_memory() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("queue.json");
    let mut queue = ScheduledQueue::load(path.clone());
    queue
        .try_push(AmbientManager::scheduled_item(request("kept", false)))
        .unwrap();
    let before = std::fs::read(&path).unwrap();
    assert!(
        queue
            .transact::<()>(|items| {
                items.clear();
                anyhow::bail!("abort")
            })
            .is_err()
    );
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert_eq!(queue.len(), 1);
    std::fs::write(&path, "not json").unwrap();
    assert!(
        queue
            .try_push(AmbientManager::scheduled_item(request("new", false)))
            .is_err()
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "not json");
    assert_eq!(queue.len(), 1);
    assert!(queue.take_ready_direct_items().is_empty());
}

#[test]
fn legacy_todo_review_entries_are_dropped_without_losing_other_schedules() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("queue.json");
    let mut queue = ScheduledQueue::load(path.clone());
    queue
        .try_push(AmbientManager::scheduled_item(request("kept", false)))
        .unwrap();
    let mut entries: Vec<serde_json::Value> = crate::storage::read_json(&path).unwrap();
    let mut legacy = entries[0].clone();
    legacy["id"] = "legacy-review".into();
    legacy["target"] = serde_json::json!({
        "type": "todo_review", "session_id": "old", "todo_id": "acceptance",
        "blocker": {"reason": "Coordinator acceptance", "review_at": "2026-10-26T00:00:00Z"}
    });
    entries.insert(0, legacy);
    crate::storage::write_json(&path, &entries).unwrap();
    let mut reloaded = ScheduledQueue::load(path.clone());
    assert_eq!(reloaded.len(), 1);
    assert_eq!(reloaded.items()[0].context, "kept");
    // The next write persists the cleaned queue.
    reloaded
        .try_push(AmbientManager::scheduled_item(request("later", false)))
        .unwrap();
    let saved: Vec<serde_json::Value> = crate::storage::read_json(&path).unwrap();
    assert_eq!(saved.len(), 2);
    assert!(saved.iter().all(|entry| entry["id"] != "legacy-review"));
}

/// The runner sat in this `open` for over an hour on a Tokio worker.
#[cfg(unix)]
#[test]
fn stalled_state_open_leaves_the_runtime_responsive() {
    use std::sync::mpsc::channel;
    use std::time::Duration;

    let _guard = crate::storage::lock_test_env();
    let dir = tempfile::tempdir().unwrap();
    let _home = HomeGuard(jcode_env::var_os("JCODE_HOME"));
    crate::env::set_var("JCODE_HOME", dir.path());
    // Opening a FIFO for reading blocks until a writer arrives.
    let state = state_path().unwrap();
    assert!(
        jcode_env::command("mkfifo")
            .arg(&state)
            .status()
            .unwrap()
            .success()
    );
    let persisted = AmbientState {
        total_cycles: 7,
        ..Default::default()
    };
    let json = serde_json::to_vec(&persisted).unwrap();

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let wait = Duration::from_secs(5);
    let (entered_tx, entered) = channel();
    let load = runtime.spawn(async move {
        let _ = entered_tx.send(());
        AmbientManager::new().map(|manager| manager.state().total_cycles)
    });
    let load_ran = entered.recv_timeout(wait).is_ok();
    let (ping_tx, ping) = channel();
    runtime.spawn(async move {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let _ = ping_tx.send(());
    });
    let timer_ran = ping.recv_timeout(wait).is_ok();
    let load_waited = !load.is_finished();

    // Release the open, then stop the runtime, before anything can fail: a
    // dropped runtime waits forever for a worker that is still in `open`.
    let (written_tx, written) = channel();
    std::thread::spawn(move || written_tx.send(std::fs::write(state, json)));
    let written = written.recv_timeout(wait);
    let loaded = runtime.block_on(async { tokio::time::timeout(wait, load).await });
    runtime.shutdown_timeout(wait);

    assert!(load_ran, "the state read never started");
    assert!(
        timer_ran,
        "a stalled ambient state open held the only worker"
    );
    assert!(load_waited, "the state read did not wait for the open");
    written.unwrap().unwrap();
    assert_eq!(loaded.unwrap().unwrap().unwrap(), 7);
}

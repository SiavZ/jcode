// Purpose: Simulate interrupted restore and mutation, failed finalization, journal replay and link changes.
// Invariants: Preserve committed state across restart and refuse unsafe or incomplete rollbacks.
// Outbound module/file tree:
// crates/jcode-base/src/file_history_tests/recovery.rs
// ├── crates/jcode-base/src/file_history.rs
// ├── crates/jcode-base/src/file_history/rewind.rs
// ├── crates/jcode-base/src/file_history/transactions.rs
// ├── crates/jcode-base/src/file_history_apply.rs
// ├── crates/jcode-base/src/file_history_load.rs
// ├── crates/jcode-base/src/file_history_tests.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn session_modes_resume_empty_first_prompt_and_consumed_ids() {
    use crate::session::Session;
    use jcode_session_types::RewindMode::*;
    let _env = crate::storage::lock_test_env();
    let (_home, work) = fixture();
    let path = work.path().join("f");
    let mut session = Session::create(None, None);
    let first = user(&mut session, "first");
    mutate(&session.id, &path, Some(b"first edit")).unwrap();
    let second = user(&mut session, "second");
    mutate(&session.id, &path, Some(b"second edit")).unwrap();
    let count = session.messages.len();
    let mut resumed = Session::load(&session.id).unwrap();
    assert_eq!(resumed.rewind_checkpoints().unwrap().len(), 2);
    let result = resumed
        .rewind_checkpoint(&second.id, FilesOnly)
        .await
        .unwrap();
    assert_eq!(result.restored_files, 1);
    assert_eq!(resumed.messages.len(), count);
    assert_eq!(fs::read(&path).unwrap(), b"first edit");
    assert_eq!(
        resumed
            .rewind_checkpoint(&second.id, FilesOnly)
            .await
            .unwrap()
            .restored_files,
        0
    );
    fs::write(&path, b"human").unwrap();
    assert!(
        resumed
            .rewind_checkpoint(&first.id, ConversationAndFiles)
            .await
            .is_err()
    );
    assert_eq!(resumed.messages.len(), count);
    assert_eq!(fs::read(&path).unwrap(), b"human");
    fs::write(&path, b"first edit").unwrap();
    resumed
        .rewind_checkpoint(&first.id, ConversationAndFiles)
        .await
        .unwrap();
    assert!(resumed.messages.is_empty());
    assert!(!path.exists());
    assert!(resumed.rewind_checkpoints().unwrap().is_empty());
    assert!(
        resumed
            .rewind_checkpoint(&second.id, FilesOnly)
            .await
            .is_err()
    );
    assert!(Session::load(&session.id).unwrap().messages.is_empty());

    let cp = user(&mut resumed, "new branch");
    mutate(&resumed.id, &path, Some(b"keep files")).unwrap();
    resumed.provider_session_id = Some("old provider".into());
    resumed.model_usage_turn_id = Some("old turn".into());
    resumed.compaction = Some(
        jcode_session_types::StoredCompactionState {
            summary_text: "discarded future".into(),
            openai_encrypted_content: None,
            covers_up_to_turn: 1,
            original_turn_count: 1,
            compacted_count: 1,
        }
        .into(),
    );
    resumed
        .rewind_checkpoint(&cp.id, ConversationOnly)
        .await
        .unwrap();
    assert_eq!(fs::read(path).unwrap(), b"keep files");
    assert!(resumed.compaction.is_none());
    assert!(resumed.provider_session_id.is_none());
    assert!(resumed.model_usage_turn_id.is_none());
}

#[test]
fn rewind_marker_prevents_old_journal_resurrection() {
    use crate::session::Session;
    let _env = crate::storage::lock_test_env();
    let (_home, _work) = fixture();
    let mut session = Session::create(None, None);
    user(&mut session, "one");
    user(&mut session, "two");
    let snapshot = crate::session::session_path(&session.id).unwrap();
    let journal = crate::session::session_journal_path_from_snapshot(&snapshot);
    assert!(journal.exists());
    session.truncate_messages(0);
    session.provider_session_id = None;
    session.compaction = None;
    let pending = snapshot.with_extension("rewind-pending.json");
    crate::storage::write_json_secret(&pending, &session).unwrap();
    crate::storage::write_json(&snapshot, &session).unwrap();
    // Simulates death after snapshot replacement but before journal cutoff.
    assert!(
        Session::load_for_remote_startup(&session.id)
            .unwrap()
            .messages
            .is_empty()
    );
    assert!(Session::load(&session.id).unwrap().messages.is_empty());
    assert!(!journal.exists());
    assert!(!pending.exists());
}

#[tokio::test]
async fn finalize_failure_keeps_committed_memory_disk_and_files_coherent() {
    use crate::session::Session;
    use jcode_session_types::RewindMode::*;
    let _env = crate::storage::lock_test_env();
    let (_home, work) = fixture();
    let path = work.path().join("f");
    let mut session = Session::create(None, None);
    let cp = user(&mut session, "first");
    mutate(&session.id, &path, Some(b"edited")).unwrap();
    FAIL_NEXT_FINALIZE.set(Some(|| ()));
    assert!(
        session
            .rewind_checkpoint(&cp.id, ConversationAndFiles)
            .await
            .is_err()
    );
    assert!(session.messages.is_empty());
    assert!(Session::load(&session.id).unwrap().messages.is_empty());
    assert!(!path.exists());
    assert!(
        session.rewind_checkpoints().unwrap().is_empty(),
        "durable transaction finishes on next read"
    );

    let cp = user(&mut session, "second");
    mutate(&session.id, &path, Some(b"keep files")).unwrap();
    FAIL_NEXT_FINALIZE.set(Some(|| ()));
    assert!(
        session
            .rewind_checkpoint(&cp.id, ConversationOnly)
            .await
            .is_err()
    );
    assert!(session.messages.is_empty());
    assert!(Session::load(&session.id).unwrap().messages.is_empty());
    assert_eq!(fs::read(path).unwrap(), b"keep files");
    assert!(session.rewind_checkpoints().unwrap().is_empty());
}

#[test]
fn interrupted_restore_rolls_back_and_missing_backup_refuses_mutation() {
    let _env = crate::storage::lock_test_env();
    let (_home, work) = fixture();
    let path = fs::canonicalize(work.path()).unwrap().join("f");
    fs::write(&path, b"before").unwrap();
    let cp = checkpoint("s", 0, "go").unwrap();
    mutate("s", &path, Some(b"after")).unwrap();
    let dir = directory("s").unwrap();
    let mut history = load(&dir).unwrap();
    let change = Change {
        path: path.clone(),
        before: history.expected[&path].clone(),
        after: history.checkpoints[0].before[&path].clone(),
    };
    history.restoring = vec![change.clone()];
    save(&dir, &history).unwrap();
    apply(&dir, &change, false).unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"before");
    load(&dir).unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"after");
    fs::remove_file(dir.join("blobs").join(change.after.blob.unwrap())).unwrap();
    assert!(restore("s", &cp.id).is_err());
    assert_eq!(fs::read(path).unwrap(), b"after");
}

#[test]
fn interrupted_mutation_changed_externally_does_not_block_the_session() {
    let _env = crate::storage::lock_test_env();
    let (_home, work) = fixture();
    let path = fs::canonicalize(work.path()).unwrap().join("f");
    fs::write(&path, b"before").unwrap();
    let cp = checkpoint("s", 0, "go").unwrap();
    mutate("s", &path, Some(b"after")).unwrap();
    let dir = directory("s").unwrap();
    let mut history = load(&dir).unwrap();
    history.pending = Some(Change {
        path: path.clone(),
        before: history.expected[&path].clone(),
        after: history.checkpoints[0].before[&path].clone(),
    });
    save(&dir, &history).unwrap();
    fs::write(&path, b"user edit").unwrap();

    mutate("s", &path, Some(b"next edit")).unwrap();
    checkpoint("s", 1, "next prompt").unwrap();
    let first = checkpoints("s")
        .unwrap()
        .into_iter()
        .find(|checkpoint| checkpoint.id == cp.id)
        .unwrap();
    assert!(!first.can_restore_files, "{first:?}");
    assert_eq!(fs::read(&path).unwrap(), b"next edit");

    // A target that can no longer be tracked (here a directory) is dropped too.
    let mut history = load(&dir).unwrap();
    history.pending = Some(Change {
        path: path.clone(),
        before: history.expected[&path].clone(),
        after: history.expected[&path].clone(),
    });
    save(&dir, &history).unwrap();
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    let other = path.with_file_name("other");
    mutate("s", &other, Some(b"unrelated")).unwrap();
    assert_eq!(fs::read(other).unwrap(), b"unrelated");
}

#[test]
fn intermediate_blobs_are_collected_and_external_unsafe_paths_do_not_block_prompts() {
    let _env = crate::storage::lock_test_env();
    let (_home, work) = fixture();
    let path = work.path().join("f");
    let cp = checkpoint("s", 0, "go").unwrap();
    for i in 0..12 {
        mutate("s", &path, Some(format!("version {i}").as_bytes())).unwrap();
    }
    assert_eq!(
        fs::read_dir(directory("s").unwrap().join("blobs"))
            .unwrap()
            .count(),
        1
    );
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    checkpoint("s", 4, "continue anyway").unwrap();
    assert!(
        !checkpoints("s")
            .unwrap()
            .iter()
            .find(|checkpoint| checkpoint.id == cp.id)
            .unwrap()
            .can_restore_files
    );
}

#[cfg(unix)]
#[test]
fn links_preserve_edit_behavior_but_disable_unsafe_restore() {
    use std::os::unix::fs::symlink;
    let _env = crate::storage::lock_test_env();
    let (_home, work) = fixture();
    let cp = checkpoint("s", 0, "prompt").unwrap();
    let real = work.path().join("real");
    fs::write(&real, b"human").unwrap();
    let link = work.path().join("link");
    symlink(&real, &link).unwrap();
    mutate("s", &link, Some(b"edit through link")).unwrap();
    assert!(!checkpoints("s").unwrap()[0].can_restore_files);
    assert!(restore("s", &cp.id).is_err());
    let parent = work.path().join("parent");
    symlink(work.path(), &parent).unwrap();
    mutate("s", &parent.join("new"), Some(b"parent alias is safe")).unwrap();
    let physical = fs::canonicalize(work.path()).unwrap().join("new");
    let history = load(&directory("s").unwrap()).unwrap();
    assert!(history.expected.contains_key(&physical));
    fs::hard_link(&real, work.path().join("alias")).unwrap();
    mutate("s", &real, Some(b"hardlink edit")).unwrap();
    assert_eq!(fs::read(real).unwrap(), b"hardlink edit");
    assert!(restore("s", &cp.id).is_err());
}

/// A rewind holds its session's history lock while it waits to persist. Prompts
/// in that session take it from Tokio workers; those in others do not wait.
#[cfg(unix)]
#[test]
fn waiting_for_the_history_lock_leaves_the_runtime_responsive() {
    use crate::session::{Session, session_journal_path};
    use std::sync::mpsc::channel;
    use std::time::Duration;

    let _env = crate::storage::lock_test_env();
    let (_home, work) = fixture();
    let mut rewound = Session::create(None, None);
    let checkpoint = user(&mut rewound, "edit");
    mutate(&rewound.id, &work.path().join("f"), Some(b"edit")).unwrap();
    let mut unrelated = Session::create(None, None);
    let mut other = rewound.clone();
    let bound = checkpoint.clone();
    let input_id = other.messages.last().unwrap().id.clone();
    let listed = other.clone();
    let mut created = other.clone();

    // Opening a FIFO for append blocks until a reader arrives.
    let mut stalled = rewound.clone();
    let text = crate::message::ContentBlock::Text {
        text: "stalled".into(),
        cache_control: None,
    };
    stalled.add_message(crate::message::Role::User, vec![text]);
    let journal = session_journal_path(&rewound.id).unwrap();
    let _ = fs::remove_file(&journal);
    assert!(
        jcode_env::command("mkfifo")
            .arg(&journal)
            .status()
            .unwrap()
            .success()
    );
    let wait = Duration::from_secs(5);
    let eventually = |ready: &dyn Fn() -> bool| {
        (0..100).any(|_| {
            std::thread::sleep(Duration::from_millis(50));
            ready()
        })
    };
    let ownership = crate::storage::jcode_dir()
        .unwrap()
        .join("session_write_locks")
        .join(format!("{}.lock", rewound.id));
    let stalled_save = std::thread::spawn(move || stalled.save());
    let save_stalled =
        eventually(&|| fs::File::open(&ownership).is_ok_and(|file| file.try_lock().is_err()));
    let rewind = std::thread::spawn(move || {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(rewound.rewind_checkpoint(&checkpoint.id, RewindMode::ConversationAndFiles))
    });
    let rewind_waits = eventually(&|| {
        let (free_tx, free) = channel();
        let id = listed.id.clone();
        std::thread::spawn(move || {
            let _ = checkpoints(&id);
            let _ = free_tx.send(());
        });
        free.recv_timeout(Duration::from_millis(200)).is_err()
    });
    let (prompted_tx, prompted) = channel();
    std::thread::spawn(move || {
        user(&mut unrelated, "prompt in another session");
        let _ = prompted_tx.send(());
    });
    let unrelated_ran = prompted.recv_timeout(wait).is_ok();

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let timer_runs = || {
        let (ping_tx, ping) = channel();
        runtime.spawn(async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            let _ = ping_tx.send(());
        });
        ping.recv_timeout(wait).is_ok()
    };
    let create = runtime.spawn(async move { created.create_rewind_checkpoint("next").is_ok() });
    let ran_during_create = timer_runs();
    let bind =
        runtime.spawn(async move { other.bind_rewind_checkpoint(&bound.id, &input_id).is_ok() });
    let ran_during_bind = timer_runs();
    let list = runtime.spawn(async move { listed.rewind_checkpoints().is_ok() });
    let ran_during_list = timer_runs();
    let all_waited = !create.is_finished() && !bind.is_finished() && !list.is_finished();

    // Release everything before anything can fail.
    let released = journal.with_extension("released");
    fs::rename(&journal, &released).unwrap();
    let (line_tx, line) = channel();
    std::thread::spawn(move || line_tx.send(fs::read_to_string(released)));
    let line = line.recv_timeout(wait);
    let results = runtime.block_on(async {
        tokio::time::timeout(wait, async { (create.await, bind.await, list.await) }).await
    });
    runtime.shutdown_timeout(wait);

    assert!(save_stalled, "the journal open did not stall");
    assert!(rewind_waits, "the rewind never took the history lock");
    assert!(unrelated_ran, "a prompt in another session waited");
    assert!(ran_during_create, "a checkpoint capture stopped the timer");
    assert!(ran_during_bind, "a checkpoint binding stopped the timer");
    assert!(ran_during_list, "a checkpoint listing stopped the timer");
    assert!(all_waited, "something did not wait for the history lock");
    line.unwrap().unwrap();
    stalled_save.join().unwrap().unwrap();
    rewind.join().unwrap().unwrap();
    // The rewind removed the checkpoint, so a binding that waited may refuse.
    let (created, bound, listed) = results.unwrap();
    assert!(created.unwrap() && listed.unwrap());
    bound.unwrap();
}

/// Every read of the rewound session's own history can stall: while resolving
/// the target, listing the restore paths, restoring files and trimming.
#[cfg(unix)]
#[test]
fn rewind_with_a_stalled_history_leaves_the_runtime_responsive() {
    use std::io::Write;
    use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};
    use std::time::{Duration, Instant};

    let _env = crate::storage::lock_test_env();
    let (_home, work) = fixture();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let mut stalls = Vec::new();
    for mode in [
        RewindMode::ConversationOnly,
        RewindMode::ConversationAndFiles,
    ] {
        let mut session = crate::session::Session::create(None, None);
        let checkpoint = user(&mut session, "edit");
        mutate(&session.id, &work.path().join("f"), Some(b"edit")).unwrap();
        let history = directory(&session.id).unwrap().join("history.json");
        let bytes = fs::read(&history).unwrap();
        let stall_next_read = || {
            let fifo = history.with_extension("fifo");
            let made = jcode_env::command("mkfifo").arg(&fifo).status().unwrap();
            assert!(made.success());
            fs::rename(&fifo, &history).unwrap();
        };
        stall_next_read();
        let rewind =
            runtime.spawn(async move { session.rewind_checkpoint(&checkpoint.id, mode).await });
        let deadline = Instant::now() + Duration::from_secs(30);
        let mut responsive = Vec::new();
        while !rewind.is_finished() && Instant::now() < deadline {
            // Opening for write without blocking succeeds only while a reader is
            // there, and that reader then waits for the bytes.
            let writer = fs::OpenOptions::new()
                .write(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(&history)
                .ok()
                .filter(|file| file.metadata().unwrap().file_type().is_fifo());
            let Some(mut writer) = writer else {
                std::thread::sleep(Duration::from_millis(5));
                continue;
            };
            let (ping_tx, ping) = std::sync::mpsc::channel();
            runtime.spawn(async move {
                tokio::time::sleep(Duration::from_millis(50)).await;
                let _ = ping_tx.send(());
            });
            responsive.push(ping.recv_timeout(Duration::from_secs(2)).is_ok());
            stall_next_read();
            writer.write_all(&bytes).unwrap();
        }
        assert!(rewind.is_finished(), "{mode:?} never finished");
        runtime.block_on(rewind).unwrap().unwrap();
        stalls.push((mode, responsive));
    }
    assert!(
        stalls
            .iter()
            .all(|(_, runs)| runs.len() > 1 && runs.iter().all(|ran| *ran)),
        "timer ran during each stalled history read: {stalls:?}"
    );
}

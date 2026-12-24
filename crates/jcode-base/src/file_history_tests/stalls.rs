// Purpose: Prove that stalled lookups and reads of file history leave the runtime and unrelated edits running.
// Invariants: Each test runs on one Tokio worker, and releases what it stalled before it can fail.
use super::*;
use std::time::Duration;

fn one_worker() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap()
}

fn timer_runs(runtime: &tokio::runtime::Runtime) -> bool {
    let (ping_tx, ping) = std::sync::mpsc::channel();
    runtime.spawn(async move {
        tokio::time::sleep(Duration::from_millis(50)).await;
        let _ = ping_tx.send(());
    });
    ping.recv_timeout(Duration::from_secs(2)).is_ok()
}

#[test]
fn a_stalled_path_lookup_delays_only_its_own_edit() {
    let _env = crate::storage::lock_test_env();
    let (_home, work) = fixture();
    let (lost, near) = (work.path().join("lost"), work.path().join("near"));
    for all in [false, true] {
        let runtime = one_worker();
        *STALLED_LOOKUP.lock().unwrap() = Some(lost.clone());
        let path = lost.clone();
        let stalled = runtime.spawn(async move {
            if all {
                lock_all([path]).await.len()
            } else {
                drop(lock(&path).await);
                1
            }
        });
        let responsive = timer_runs(&runtime);
        let near = near.clone();
        let (locked_tx, locked) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            drop(futures::executor::block_on(lock(&near)));
            let _ = locked_tx.send(());
        });
        let near_locked = locked.recv_timeout(Duration::from_secs(2)).is_ok();
        let waited = !stalled.is_finished();
        *STALLED_LOOKUP.lock().unwrap() = None;
        assert_eq!(runtime.block_on(stalled).unwrap(), 1);
        assert!(responsive, "the lookup stopped the timer (all: {all})");
        assert!(near_locked, "another edit waited for the lookup");
        assert!(waited, "the lookup did not stall");
    }
}

/// A rewind that failed after its commit reads the saved session to learn
/// whether the conversation moved. That read can stall too.
#[test]
fn reading_back_a_failed_rewind_leaves_the_runtime_responsive() {
    use std::io::Write;
    use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};
    static SNAPSHOT: Mutex<Option<(PathBuf, Vec<u8>)>> = Mutex::new(None);

    let _env = crate::storage::lock_test_env();
    let (_home, work) = fixture();
    let mut session = crate::session::Session::create(None, None);
    let checkpoint = user(&mut session, "edit");
    mutate(&session.id, &work.path().join("f"), Some(b"edit")).unwrap();
    session.save().unwrap();
    let snapshot = crate::session::session_path(&session.id).unwrap();
    *SNAPSHOT.lock().unwrap() = Some((snapshot.clone(), Vec::new()));
    let runtime = one_worker();
    let rewind = runtime.spawn(async move {
        FAIL_NEXT_FINALIZE.set(Some(|| {
            let mut slot = SNAPSHOT.lock().unwrap();
            let (path, bytes) = slot.as_mut().unwrap();
            *bytes = fs::read(&*path).unwrap();
            let fifo = path.with_extension("fifo");
            let made = jcode_env::command("mkfifo").arg(&fifo).status().unwrap();
            assert!(made.success());
            fs::rename(&fifo, &*path).unwrap();
        }));
        let mode = RewindMode::ConversationAndFiles;
        let result = session.rewind_checkpoint(&checkpoint.id, mode).await;
        (result.is_err(), session.messages.len())
    });
    let mut responsive = None;
    for _ in 0..2000 {
        // Opens only while a reader waits for the bytes.
        let writer = fs::OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&snapshot)
            .ok()
            .filter(|file| file.metadata().unwrap().file_type().is_fifo());
        if let Some(mut writer) = writer {
            responsive.get_or_insert_with(|| timer_runs(&runtime));
            let bytes = SNAPSHOT.lock().unwrap().as_ref().unwrap().1.clone();
            // Later reads find the file itself again.
            let plain = snapshot.with_extension("plain");
            fs::write(&plain, &bytes).unwrap();
            fs::rename(&plain, &snapshot).unwrap();
            writer.write_all(&bytes).unwrap();
        }
        if rewind.is_finished() {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let (failed, messages) = runtime.block_on(rewind).unwrap();
    assert!(failed, "the finalization did not fail");
    assert_eq!(messages, 0, "the committed rewind stays");
    assert_eq!(responsive, Some(true), "the read stopped the timer");
}

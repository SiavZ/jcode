// Purpose: Coordinate session file locks, pending rewinds, shutdown draining and snapshot replacement.
// Invariants: Finish pending rewinds before replay and refuse ordinary checkpoints that would erase durable conversations.
// Outbound module/file tree:
// crates/jcode-base/src/session/persistence.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session/creation.rs
// ├── crates/jcode-base/src/session/lifecycle.rs
// ├── crates/jcode-base/src/session/messages.rs
// ├── crates/jcode-base/src/session/persist_state.rs
// ├── crates/jcode-base/src/session/persistence/load.rs
// ├── crates/jcode-base/src/session/persistence/save.rs
// ├── crates/jcode-base/src/session/record.rs
// ├── crates/jcode-base/src/session/storage_paths.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tempfile [test]
// Inbound consuming file tree:
// crates/jcode-base/src/session/persistence.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session/persistence/load.rs
// └── crates/jcode-base/src/session/persistence/save.rs
mod load;
mod save;

use anyhow::{Result, bail};
use chrono::Utc;
use std::path::{Path, PathBuf};
use std::time::Instant;

use super::Session;
use super::storage_paths::{file_len_or_zero, session_journal_path_from_snapshot, session_path};
use crate::storage;

pub(super) static REWIND_PERSIST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn rewind_pending_path(snapshot: &Path) -> PathBuf {
    snapshot.with_extension("rewind-pending.json")
}

/// A rewind snapshot supersedes the entire old append journal. Its durable
/// intent must survive the interval between replacing the snapshot and deleting
/// that journal, otherwise replay would resurrect the removed future.
fn finish_pending_rewind_unlocked(snapshot: &Path) -> Result<()> {
    let pending = rewind_pending_path(snapshot);
    let bytes = match std::fs::read(&pending) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    let _: Session = serde_json::from_slice(&bytes)?;
    storage::write_bytes(snapshot, &bytes)?;
    match std::fs::remove_file(session_journal_path_from_snapshot(snapshot)) {
        Ok(()) => (),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
        Err(error) => return Err(error.into()),
    }
    #[cfg(unix)]
    if let Some(parent) = snapshot.parent() {
        std::fs::File::open(parent)?.sync_all()?;
    }
    std::fs::remove_file(pending)?;
    #[cfg(unix)]
    if let Some(parent) = snapshot.parent() {
        std::fs::File::open(parent)?.sync_all()?;
    }
    Ok(())
}

/// Every load waits here while any session's save is stalled.
fn finish_pending_rewind(snapshot: &Path) -> Result<()> {
    crate::util::run_blocking_io(|| {
        let _guard = REWIND_PERSIST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        finish_pending_rewind_unlocked(snapshot)
    })
}

/// Held (shared) for the duration of every session save. Shutdown takes it
/// exclusively so `process::exit` cannot land between a checkpoint's snapshot
/// write and its journal delete (#1632).
static SAVES_IN_FLIGHT: std::sync::RwLock<()> = std::sync::RwLock::new(());

/// Block until no session save is in progress (or `timeout` elapses), then
/// keep new saves from starting. Call right before exiting the process.
/// Returns `true` when all in-flight saves finished in time.
pub fn drain_saves_for_shutdown(timeout: std::time::Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        match SAVES_IN_FLIGHT.try_write() {
            Ok(guard) => {
                // Leak the guard: saves stay blocked until the process exits.
                std::mem::forget(guard);
                return true;
            }
            Err(std::sync::TryLockError::Poisoned(poisoned)) => {
                std::mem::forget(poisoned.into_inner());
                return true;
            }
            Err(std::sync::TryLockError::WouldBlock) => {
                if Instant::now() >= deadline {
                    return false;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
    }
}

impl Session {
    /// Keep a cloud handoff's revision check and lease update atomic with
    /// snapshot and journal writes, including saves from another process.
    pub fn lock_persistence(session_id: &str) -> Result<std::fs::File> {
        anyhow::ensure!(
            Path::new(session_id).file_name() == Some(std::ffi::OsStr::new(session_id)),
            "invalid session id"
        );
        let directory = storage::jcode_dir()?.join("session_write_locks");
        std::fs::create_dir_all(&directory)?;
        let lock = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(directory.join(format!("{session_id}.lock")))?;
        lock.lock()?;
        Ok(lock)
    }

    fn pre_wipe_backup_path(path: &Path, timestamp: i64) -> PathBuf {
        let file_name = path
            .file_name()
            .map(|name| name.to_string_lossy())
            .unwrap_or_default();
        path.with_file_name(format!("{file_name}.pre-wipe-{timestamp}.bak"))
    }

    /// Preserve the last durable transcript before an empty in-memory session
    /// can replace it. This is deliberately best-effort: the hard rejection in
    /// `checkpoint_snapshot` is what prevents data loss, while these copies make
    /// recovery possible if another caller ever bypasses that invariant.
    fn guard_snapshot_shrink(&self, snapshot_path: &Path, journal_path: &Path) {
        const MIN_TRANSCRIPT_SNAPSHOT_BYTES: u64 = 4 * 1024;

        if !self.messages.is_empty()
            || file_len_or_zero(snapshot_path) <= MIN_TRANSCRIPT_SNAPSHOT_BYTES
        {
            return;
        }

        let timestamp = Utc::now().timestamp_millis();
        let snapshot_backup = Self::pre_wipe_backup_path(snapshot_path, timestamp);
        let journal_backup = Self::pre_wipe_backup_path(journal_path, timestamp);
        let mut backup_errors = Vec::new();

        if let Err(err) = std::fs::copy(snapshot_path, &snapshot_backup) {
            backup_errors.push(format!("snapshot {}: {err}", snapshot_backup.display()));
        }
        if journal_path.exists()
            && let Err(err) = std::fs::copy(journal_path, &journal_backup)
        {
            backup_errors.push(format!("journal {}: {err}", journal_backup.display()));
        }

        let fields = vec![
            ("phase", "pre_wipe_backup".to_string()),
            ("session_id", self.id.clone()),
            ("snapshot_path", snapshot_path.display().to_string()),
            ("snapshot_backup", snapshot_backup.display().to_string()),
            ("journal_backup", journal_backup.display().to_string()),
            ("errors", backup_errors.join("; ")),
        ];
        crate::logging::event_warn("SESSION_PERSISTENCE", fields);
    }

    fn checkpoint_snapshot(&mut self, snapshot_path: &Path, journal_path: &Path) -> Result<()> {
        // Remote `/restart` and `/reload` save the client's stub; writing it as a
        // snapshot wiped the server-owned transcript and deleted its journal.
        if self.persist_state.transcript_stripped && snapshot_path.exists() {
            bail!(
                "refusing to checkpoint transcript-less stub of session {} over the persisted transcript",
                self.id
            );
        }
        let destructive_empty_checkpoint = self.messages.is_empty()
            && self.persist_state.messages_len > 0
            && snapshot_path.exists();
        if destructive_empty_checkpoint {
            self.guard_snapshot_shrink(snapshot_path, journal_path);
            bail!(
                "refusing to replace non-empty persisted transcript for session {} with an empty checkpoint",
                self.id
            );
        }
        self.guard_snapshot_shrink(snapshot_path, journal_path);
        self.trim_env_snapshots();
        storage::write_json_fast(snapshot_path, self)?;
        if journal_path.exists() {
            let _ = std::fs::remove_file(journal_path);
        }
        self.reset_persist_state(true);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::message::{ContentBlock, Role};

    fn pre_wipe_backups(dir: &Path) -> Vec<PathBuf> {
        std::fs::read_dir(dir)
            .unwrap()
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .filter(|path| path.to_string_lossy().contains(".pre-wipe-"))
            .collect()
    }

    #[test]
    fn empty_checkpoint_preserves_and_refuses_to_wipe_large_transcript() {
        let dir = tempfile::tempdir().unwrap();
        let snapshot_path = dir.path().join("session_guard.json");
        let journal_path = dir.path().join("session_guard.jsonl");
        let original_snapshot = vec![b'x'; 5 * 1024];
        let original_journal = b"durable journal tail\n";
        std::fs::write(&snapshot_path, &original_snapshot).unwrap();
        std::fs::write(&journal_path, original_journal).unwrap();

        let mut session = Session::create_with_id("session_guard".into(), None, None);
        session.persist_state.snapshot_exists = true;
        session.persist_state.messages_len = 686;

        let error = session
            .checkpoint_snapshot(&snapshot_path, &journal_path)
            .unwrap_err();
        assert!(error.to_string().contains("refusing to replace"));
        assert_eq!(std::fs::read(&snapshot_path).unwrap(), original_snapshot);
        assert_eq!(std::fs::read(&journal_path).unwrap(), original_journal);

        let backups = pre_wipe_backups(dir.path());
        assert_eq!(backups.len(), 2);
        assert!(backups.iter().any(|path| {
            path.to_string_lossy().contains(".json.pre-wipe-")
                && std::fs::read(path).unwrap() == original_snapshot
        }));
        assert!(backups.iter().any(|path| {
            path.to_string_lossy().contains(".jsonl.pre-wipe-")
                && std::fs::read(path).unwrap() == original_journal
        }));
    }

    #[test]
    fn stripped_remote_stub_cannot_checkpoint_over_transcript() {
        let dir = tempfile::tempdir().unwrap();
        let snapshot_path = dir.path().join("session_stub.json");
        let journal_path = dir.path().join("session_stub.jsonl");
        let original_snapshot = vec![b'x'; 5 * 1024];
        std::fs::write(&snapshot_path, &original_snapshot).unwrap();
        std::fs::write(&journal_path, b"journal tail\n").unwrap();

        let mut session = Session::create_with_id("session_stub".into(), None, None);
        session.persist_state.snapshot_exists = true;
        session.persist_state.messages_len = 3;
        session.strip_transcript_for_remote_client();
        // `/restart` changes status, which forces a full snapshot.
        session.set_status(crate::session::SessionStatus::Reloaded);

        let error = session
            .checkpoint_snapshot(&snapshot_path, &journal_path)
            .unwrap_err();
        assert!(error.to_string().contains("transcript-less stub"));
        assert_eq!(std::fs::read(&snapshot_path).unwrap(), original_snapshot);
        assert!(journal_path.exists());
    }

    #[test]
    fn non_empty_shrink_checkpoint_remains_allowed_without_pre_wipe_backup() {
        let dir = tempfile::tempdir().unwrap();
        let snapshot_path = dir.path().join("session_compacted.json");
        let journal_path = dir.path().join("session_compacted.jsonl");
        std::fs::write(&snapshot_path, vec![b'x'; 5 * 1024]).unwrap();
        std::fs::write(&journal_path, b"old journal\n").unwrap();

        let mut session = Session::create_with_id("session_compacted".into(), None, None);
        session.add_message(
            Role::User,
            vec![ContentBlock::Text {
                text: "retained compacted message".into(),
                cache_control: None,
            }],
        );
        session.persist_state.snapshot_exists = true;
        session.persist_state.messages_len = 2;

        session
            .checkpoint_snapshot(&snapshot_path, &journal_path)
            .unwrap();
        assert!(!journal_path.exists());
        assert!(pre_wipe_backups(dir.path()).is_empty());
        let restored: Session = storage::read_json(&snapshot_path).unwrap();
        assert_eq!(restored.messages.len(), 1);
    }

    #[test]
    fn small_empty_snapshot_is_rejected_without_creating_noise_backup() {
        let dir = tempfile::tempdir().unwrap();
        let snapshot_path = dir.path().join("session_small.json");
        let journal_path = dir.path().join("session_small.jsonl");
        let original = b"small metadata stub";
        std::fs::write(&snapshot_path, original).unwrap();

        let mut session = Session::create_with_id("session_small".into(), None, None);
        session.persist_state.snapshot_exists = true;
        session.persist_state.messages_len = 1;

        assert!(
            session
                .checkpoint_snapshot(&snapshot_path, &journal_path)
                .is_err()
        );
        assert_eq!(std::fs::read(&snapshot_path).unwrap(), original);
        assert!(pre_wipe_backups(dir.path()).is_empty());
    }
}

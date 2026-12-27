// Purpose: Persist per-session provider deadlines, retry charges and terminal markers with generation checks.
// Invariants: Serialize disk mutations, distinguish unreadable records from missing ones and prevent failed deletion from reviving a completed wait.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/usage_limit_resume_state.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume/policy.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── external: tempfile [test]
// └── external: uuid [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/usage_limit_resume_state.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/cancellation.rs
// ├── crates/jcode-app-core/src/server/headless_durable_recovery_tests.rs
// ├── crates/jcode-app-core/src/server/headless_recovery.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume/driver.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume/tickets.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume/turn.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume_part_01_tests.rs
// └── crates/jcode-app-core/src/server/usage_limit_resume_restore_tests.rs
//! Durable provider waits. Dropping an in-memory task must not consume a record.
use super::ResumeKind;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

static IO: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResumeState {
    pub session_id: String,
    pub generation: String,
    pub resume_at: chrono::DateTime<chrono::Utc>,
    pub quota_resumes_used: u32,
    pub overload_resumes_used: u32,
    pub kind: ResumeKind,
    pub system_reminder: Option<String>,
    #[serde(default)]
    pub in_flight: bool,
    /// Message count and last message id of the transcript this wait parked
    /// on. Only a wait bound to a session's exact transcript resumes when a
    /// client reattaches after a restart; a record without it never does.
    #[serde(default)]
    pub transcript: Option<(usize, String)>,
    /// The turn started a tool, finished or not. `None`: an older record.
    pub ran_tools: Option<bool>,
    /// Calls and other work of the turn that no saved message tells of. Empty:
    /// the transcript tells of everything. `None`: an older record.
    #[serde(default)]
    pub open_calls: Option<Vec<String>>,
    /// Least wait after an attach. shortcut: a time margin, not a handshake.
    #[serde(skip)]
    pub margin: std::time::Duration,
    /// Committed before unlinking. A failed unlink must never resurrect work.
    #[serde(default)]
    pub terminal: bool,
}

fn path(session_id: &str) -> Result<PathBuf> {
    // Hex encoding is injective, unlike replacing punctuation with underscores.
    let name: String = session_id
        .as_bytes()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Ok(crate::storage::jcode_dir()?
        .join("provider-waits")
        .join(format!("{name}.json")))
}

fn read_at(path: &Path) -> Result<Option<ResumeState>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(
            serde_json::from_slice(&bytes).context("Invalid provider-wait record")?,
        )),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn write_at(path: &Path, state: &ResumeState) -> Result<()> {
    let parent = path.parent().context("Provider-wait path has no parent")?;
    std::fs::create_dir_all(parent)?;
    let temporary = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
    let result = (|| -> Result<()> {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temporary)?;
        file.write_all(&serde_json::to_vec(state)?)?;
        file.sync_all()?;
        std::fs::rename(&temporary, path)?;
        sync_parent(parent)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(temporary);
    }
    result
}

fn sync_parent(parent: &Path) -> Result<()> {
    #[cfg(unix)]
    std::fs::File::open(parent)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = parent;
    Ok(())
}

pub fn load(session_id: &str) -> Result<Option<ResumeState>> {
    let _io = IO.lock().unwrap_or_else(|p| p.into_inner());
    let state = read_pending_at(&path(session_id)?)?;
    anyhow::ensure!(
        state.as_ref().is_none_or(|s| s.session_id == session_id),
        "Provider-wait session mismatch"
    );
    Ok(state)
}

fn read_pending_at(path: &Path) -> Result<Option<ResumeState>> {
    Ok(read_at(path)?.filter(|state| !state.terminal))
}

/// The sessions whose wait is on disk and was not sent yet.
pub fn parked() -> Result<Vec<String>> {
    let _io = IO.lock().unwrap_or_else(|p| p.into_inner());
    let folder = crate::storage::jcode_dir()?.join("provider-waits");
    let mut sessions = Vec::new();
    for entry in std::fs::read_dir(folder).into_iter().flatten() {
        let file = entry?.path();
        // An unreadable one is reported when its session is attached.
        if let Ok(Some(state)) = read_pending_at(&file)
            && !state.in_flight
            && path(&state.session_id)? == file
        {
            sessions.push(state.session_id);
        }
    }
    Ok(sessions)
}

/// `expected` makes updates conditional; a cancellation or newer turn wins.
pub fn save(state: &ResumeState, expected: Option<&str>) -> Result<bool> {
    let _io = IO.lock().unwrap_or_else(|p| p.into_inner());
    let path = path(&state.session_id)?;
    if let Some(expected) = expected
        && !read_at(&path)?.is_some_and(|s| !s.terminal && s.generation == expected)
    {
        return Ok(false);
    }
    write_at(&path, state)?;
    Ok(true)
}

/// Take the wait from the runner that owns it, and keep it for the next one.
pub fn rotate(session_id: &str) -> Result<bool> {
    let _io = IO.lock().unwrap_or_else(|p| p.into_inner());
    let path = path(session_id)?;
    let Some(mut state) = read_pending_at(&path)? else {
        return Ok(false);
    };
    state.generation = uuid::Uuid::new_v4().to_string();
    write_at(&path, &state)?;
    Ok(true)
}

pub fn clear(session_id: &str, expected: Option<&str>) -> Result<bool> {
    let _io = IO.lock().unwrap_or_else(|p| p.into_inner());
    clear_at(&path(session_id)?, expected)
}

fn clear_at(path: &Path, expected: Option<&str>) -> Result<bool> {
    clear_at_with_remover(path, expected, |path| std::fs::remove_file(path))
}

fn clear_at_with_remover(
    path: &Path,
    expected: Option<&str>,
    remove: impl FnOnce(&Path) -> std::io::Result<()>,
) -> Result<bool> {
    if expected.is_none() && read_at(path).is_err() {
        return Ok(remove(path).map(|()| true)?);
    }
    let Some(mut state) = read_at(path)? else {
        return Ok(false);
    };
    if expected.is_some_and(|generation| state.generation != generation) {
        return Ok(false);
    }
    // Persist terminal intent first. Only this commit is required for success:
    // unlink is housekeeping and cannot turn terminal work back into a wait.
    state.terminal = true;
    let parent = path.parent().context("Provider-wait path has no parent")?;
    if let Err(error) = write_at(path, &state) {
        // A full disk still takes a removal. Nothing else ends this wait now,
        // so the removal has to outlast a power loss.
        let removed = remove(path).map_err(anyhow::Error::from);
        return match removed.and_then(|()| sync_parent(parent)) {
            Ok(()) => Ok(true),
            Err(removal) => {
                Err(error.context(format!("The record was not removed either: {removal:#}")))
            }
        };
    }
    if let Err(error) = remove(path) {
        crate::logging::warn(&format!(
            "Could not remove terminal provider-wait record: {error}"
        ));
        return Ok(true);
    }
    if let Err(error) = sync_parent(parent) {
        crate::logging::warn(&format!(
            "Could not sync terminal provider-wait removal: {error}"
        ));
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(generation: &str) -> ResumeState {
        ResumeState {
            session_id: "worker".into(),
            generation: generation.into(),
            resume_at: chrono::Utc::now() + chrono::Duration::hours(2),
            quota_resumes_used: 2,
            overload_resumes_used: 1,
            kind: ResumeKind::UsageLimit,
            system_reminder: Some("continue original turn".into()),
            in_flight: false,
            transcript: None,
            ran_tools: None,
            open_calls: None,
            margin: Default::default(),
            terminal: false,
        }
    }

    #[test]
    fn durable_wait_roundtrip_preserves_deadline_budget_and_reminder() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("wait.json");
        let original = state("first");
        write_at(&path, &original).unwrap();
        let restored = read_at(&path).unwrap().unwrap();
        assert_eq!(restored.resume_at, original.resume_at);
        assert_eq!(restored.quota_resumes_used, 2);
        assert_eq!(restored.overload_resumes_used, 1);
        assert_eq!(restored.system_reminder, original.system_reminder);
    }

    #[test]
    fn stale_generation_cannot_clear_successor_and_explicit_cancel_clears_disk_only_wait() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("wait.json");
        write_at(&path, &state("successor")).unwrap();
        assert!(!clear_at(&path, Some("old")).unwrap());
        assert!(read_at(&path).unwrap().is_some());
        assert!(clear_at(&path, None).unwrap());
        assert!(read_at(&path).unwrap().is_none());
    }

    #[test]
    fn malformed_record_and_failed_write_are_errors_not_missing_waits() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("wait.json");
        std::fs::write(&path, b"not valid json").unwrap();
        assert!(read_at(&path).is_err());
        assert!(clear_at(&path, Some("first")).is_err());
        // A regular file cannot be the parent directory of a wait record.
        let blocker = dir.path().join("not-a-directory");
        std::fs::write(&blocker, b"block").unwrap();
        assert!(write_at(&blocker.join("wait.json"), &state("first")).is_err());
    }

    /// Like a full disk: no new file can be made, but the old one can go. The
    /// name of the temporary file is longer than a file name may be.
    #[cfg(unix)]
    #[test]
    fn a_stop_that_cannot_write_removes_the_record_of_its_generation() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(format!("{}.json", "a".repeat(230)));
        let record = serde_json::to_vec(&state("first")).unwrap();
        for expected in [Some("first"), None] {
            std::fs::write(&path, &record).unwrap();
            assert!(write_at(&path, &state("first")).is_err());
            assert!(!clear_at(&path, Some("other")).unwrap());
            assert!(read_pending_at(&path).unwrap().is_some());
            assert!(clear_at(&path, expected).unwrap(), "{expected:?}");
            assert!(!path.exists(), "{expected:?}");
        }
        std::fs::write(&path, &record).unwrap();
        let refused = clear_at_with_remover(&path, None, |_| {
            Err(std::io::ErrorKind::PermissionDenied.into())
        });
        assert!(refused.is_err(), "the record is still resumable");
        assert!(read_pending_at(&path).unwrap().is_some());
    }

    #[test]
    fn unlink_failure_leaves_terminal_tombstone_not_resumable_wait() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("wait.json");
        write_at(&path, &state("first")).unwrap();
        assert!(
            clear_at_with_remover(&path, Some("first"), |_| {
                Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "injected unlink failure",
                ))
            })
            .unwrap()
        );
        let restored = read_at(&path).unwrap().unwrap();
        assert!(restored.terminal, "completion must commit before unlink");
        assert!(
            read_pending_at(&path).unwrap().is_none(),
            "restart loader must not return a completed turn"
        );
    }
}

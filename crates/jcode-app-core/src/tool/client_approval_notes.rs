// Purpose: Keep on disk which sessions an approving host is responsible for, and which have an approval nobody answered.
// Invariants: With no host routing, these notes alone decide; what cannot be read or written refuses, and two changes of one session never overlap.
use anyhow::{Context, Result};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};

/// The session has an approval that was asked and not answered.
pub(super) const LOST: &str = "lost-approvals";
/// A host is responsible for the session's approvals. The note holds the access
/// it last declared: `full`, or anything else for a host that asks.
pub(super) const HOSTED: &str = "approval-hosts";
/// When Jcode first kept these notes. An older session may have had a host that
/// nobody noted.
const SINCE: &str = "approval-hosts.since";
const FULL: &[u8] = b"full";
const ASKS: &[u8] = b"asks";

/// What the disk should say of a session's host but does not, because a write
/// or a removal failed: its access, or `None` for no host and no lost approval.
static UNSAVED: LazyLock<Mutex<HashMap<String, Option<bool>>>> = LazyLock::new(Default::default);
static LOCKS: LazyLock<Mutex<HashMap<String, Arc<Mutex<()>>>>> = LazyLock::new(Default::default);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Run one change of `session_id`'s approvals. It may touch the disk, so it
/// holds up this session only. Must not be nested.
pub(super) fn exclusive<T>(session_id: &str, change: impl FnOnce() -> T) -> T {
    let session = {
        let mut locks = lock(&LOCKS);
        locks.retain(|_, held| Arc::strong_count(held) > 1);
        Arc::clone(locks.entry(session_id.to_string()).or_default())
    };
    let _held = lock(&session);
    change()
}

pub(super) fn path(kind: &str, session_id: &str) -> Result<PathBuf> {
    #[cfg(test)]
    super::host_tests::stall(session_id);
    anyhow::ensure!(
        !session_id.contains(['/', '\\']),
        "not a session id: {session_id}"
    );
    Ok(crate::storage::jcode_dir()?.join(kind).join(session_id))
}

fn read(kind: &str, session_id: &str) -> Result<Option<Vec<u8>>> {
    let path = path(kind, session_id)?;
    match std::fs::read(&path) {
        Ok(note) => Ok(Some(note)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("cannot read {}", path.display())),
    }
}

fn write(kind: &str, session_id: &str, note: &[u8]) -> Result<()> {
    if read(kind, session_id).is_ok_and(|now| now.as_deref() == Some(note)) {
        return Ok(());
    }
    let path = path(kind, session_id)?;
    crate::util::run_blocking_io(|| crate::storage::write_bytes(&path, note))
        .with_context(|| format!("cannot write {}", path.display()))
}

fn remove(kind: &str, session_id: &str) -> Result<()> {
    let path = path(kind, session_id)?;
    match std::fs::remove_file(&path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            Err(error).with_context(|| format!("cannot remove {}", path.display()))
        }
        _ => Ok(()),
    }
}

fn unsaved(session_id: &str, wanted: Option<Option<bool>>) {
    let mut unsaved = lock(&UNSAVED);
    match wanted {
        Some(wanted) => unsaved.insert(session_id.to_string(), wanted),
        None => unsaved.remove(session_id),
    };
}

/// Try again what failed before.
fn settle(session_id: &str) -> Result<()> {
    let wanted = lock(&UNSAVED).get(session_id).copied();
    match wanted {
        Some(Some(full)) => host(session_id, full),
        Some(None) => release(session_id),
        None => Ok(()),
    }
}

/// A host is responsible from now on, and declared this access.
pub(super) fn host(session_id: &str, full: bool) -> Result<()> {
    let saved = write(HOSTED, session_id, if full { FULL } else { ASKS });
    if saved.is_err()
        && !full
        && let Ok(path) = path(HOSTED, session_id)
        && path.is_file()
        && let Err(error) = std::fs::File::create(&path)
    {
        // An empty note asks too, and needs no room on a full disk.
        crate::logging::warn(&format!(
            "{} may still grant full access: {error}",
            path.display()
        ));
    }
    unsaved(session_id, saved.is_err().then_some(Some(full)));
    saved
}

/// Whether the last host declared full access. `None`: no host is responsible.
pub(super) fn full(session_id: &str) -> Option<bool> {
    if let Some(wanted) = lock(&UNSAVED).get(session_id).copied() {
        return wanted;
    }
    match read(HOSTED, session_id) {
        Ok(note) => note.map(|access| access == FULL),
        Err(_) => Some(false),
    }
}

/// The host that was noted last never routed.
pub(super) fn no_host(session_id: &str) {
    if let Err(error) = remove(HOSTED, session_id) {
        crate::logging::warn(&format!(
            "Gated calls of {session_id} stay refused: {error:#}"
        ));
    }
}

/// A person took the session over: no host is responsible, nothing is lost.
pub(super) fn release(session_id: &str) -> Result<()> {
    // Both, whatever becomes of the first.
    let removed = [LOST, HOSTED].map(|kind| remove(kind, session_id));
    let removed: Result<()> = removed.into_iter().collect();
    unsaved(session_id, removed.is_err().then_some(None));
    removed
}

/// An approval is about to be asked. Without its note a restart would forget it.
pub(super) fn asking(session_id: &str) -> Result<()> {
    settle(session_id)?;
    write(LOST, session_id, b"")
}

/// No approval is open or lost any more.
pub(super) fn none_open(session_id: &str) {
    if let Err(error) = remove(LOST, session_id) {
        crate::logging::warn(&format!(
            "Gated calls of {session_id} stay refused once its host leaves: {error:#}"
        ));
    }
}

/// Whether gated calls are refused while no host routes the session. An error
/// refuses too, and says which file is in the way.
pub(super) fn refuse(session_id: &str) -> Result<bool> {
    settle(session_id)?;
    let lost = read(LOST, session_id)?.is_some();
    Ok(read(HOSTED, session_id)?.is_some_and(|access| access != FULL) || lost)
}

/// Whether a session made then may have had a host that no note tells of.
pub(super) fn predates_notes(created: chrono::DateTime<chrono::Utc>) -> bool {
    let since = || -> Result<_> {
        let path = crate::storage::jcode_dir()?.join(SINCE);
        let since = std::fs::read_to_string(&path)
            .with_context(|| format!("cannot read {}", path.display()))?;
        chrono::DateTime::parse_from_rfc3339(since.trim())
            .with_context(|| format!("no time in {}", path.display()))
    };
    match since() {
        Ok(since) => created < since,
        Err(error) => {
            crate::logging::warn(&format!(
                "Parked waits stay until a client attaches: {error:#}"
            ));
            true
        }
    }
}

/// At daemon start: remember since when hosts are noted, and drop the notes of
/// sessions that were deleted. Jcode itself never deletes one.
pub(crate) fn sweep() -> Result<()> {
    let home = crate::storage::jcode_dir()?;
    let since = home.join(SINCE);
    if !since.exists() {
        crate::storage::write_bytes(&since, chrono::Utc::now().to_rfc3339().as_bytes())?;
    }
    // A folder that is not there now may be back later, with its sessions.
    if std::fs::read_dir(home.join("sessions")).is_err() {
        return Ok(());
    }
    for kind in [LOST, HOSTED] {
        for note in std::fs::read_dir(home.join(kind)).into_iter().flatten() {
            let note = note?;
            let Ok(session_id) = note.file_name().into_string() else {
                continue;
            };
            // A new session is saved only with its first message.
            // A note from the future, after a clock change, is not old.
            let Ok(age) = note.metadata()?.modified()?.elapsed() else {
                continue;
            };
            if age > std::time::Duration::from_secs(24 * 3600)
                && !crate::session::session_exists(&session_id)
            {
                exclusive(&session_id, || remove(kind, &session_id))?;
            }
        }
    }
    Ok(())
}

/// The next daemon has only what is on disk.
#[cfg(test)]
pub(super) fn restart(session_id: &str) {
    unsaved(session_id, None);
}

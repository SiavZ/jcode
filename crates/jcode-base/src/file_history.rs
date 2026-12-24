// Purpose: Represent file snapshots, coordinate path locks and persist content-addressed history and conversation boundaries.
// Invariants: Reject unsafe paths, verify blob digests and compare saved conversation identity before accepting a rewind.
// Outbound module/file tree:
// crates/jcode-base/src/file_history.rs
// ├── crates/jcode-base/src/file_history/attributes.rs
// ├── crates/jcode-base/src/file_history/rewind.rs
// ├── crates/jcode-base/src/file_history/transactions.rs
// ├── crates/jcode-base/src/file_history_apply.rs
// ├── crates/jcode-base/src/file_history_conversation.rs
// ├── crates/jcode-base/src/file_history_link_count.rs
// ├── crates/jcode-base/src/file_history_listing_tests.rs
// ├── crates/jcode-base/src/file_history_load.rs
// ├── crates/jcode-base/src/file_history_tests.rs
// ├── crates/jcode-base/src/file_history_windows.rs
// ├── crates/jcode-base/src/file_history_windows_owner_tests.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: hex [runtime]
// ├── external: serde [runtime]
// ├── external: sha2 [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/file_history.rs
// ├── crates/jcode-app-core/src/agent_tests/rewind/recovery.rs
// ├── crates/jcode-app-core/src/tool/apply_patch.rs
// ├── crates/jcode-app-core/src/tool/edit.rs
// ├── crates/jcode-app-core/src/tool/file_lock.rs
// ├── crates/jcode-app-core/src/tool/patch.rs
// ├── crates/jcode-app-core/src/tool/write.rs
// ├── crates/jcode-base/src/file_history/rewind.rs
// ├── crates/jcode-base/src/file_history/transactions.rs
// ├── crates/jcode-base/src/file_history_acl_tests.rs
// ├── crates/jcode-base/src/file_history_apply.rs
// ├── crates/jcode-base/src/file_history_conversation.rs
// ├── crates/jcode-base/src/file_history_link_count.rs
// ├── crates/jcode-base/src/file_history_listing_tests.rs
// ├── crates/jcode-base/src/file_history_load.rs
// ├── crates/jcode-base/src/file_history_tests.rs
// ├── crates/jcode-base/src/file_history_tests/attributes.rs
// ├── crates/jcode-base/src/file_history_tests/recovery.rs
// ├── crates/jcode-base/src/file_history_tests/transcript.rs
// ├── crates/jcode-base/src/file_history_windows_owner_tests.rs
// ├── crates/jcode-base/src/lib.rs
// └── crates/jcode-base/src/session/rewind.rs
//! Durable, tool-scoped file checkpoints. Never snapshots or resets a worktree.
//!
//! Before-images and intended outcomes are durable before a tracked mutation.
//! Restores compare bytes, existence and permissions, and refuse external changes.
use anyhow::{Context, Result, ensure};
use jcode_session_types::RewindCheckpoint;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

#[path = "file_history_conversation.rs"]
mod conversation;

#[path = "file_history_link_count.rs"]
mod link_count;
use link_count::aliased_target;
#[cfg(any(unix, windows))]
use link_count::single_link;

const MAX_CHECKPOINTS: usize = 100;

/// Serializes the use of one session's history. A rewind holds it while it
/// waits for its files, so other sessions must not share it. Edited files have
/// their own locks (see [`lock`]).
fn history_lock(session_id: &str) -> Arc<Mutex<()>> {
    static LOCKS: Mutex<BTreeMap<String, Arc<Mutex<()>>>> = Mutex::new(BTreeMap::new());
    let mut locks = LOCKS.lock().unwrap_or_else(|error| error.into_inner());
    locks.retain(|_, lock| Arc::strong_count(lock) > 1);
    locks.entry(session_id.to_owned()).or_default().clone()
}

#[cfg(test)]
thread_local! {
    /// Runs, then makes the next finalization fail.
    static FAIL_NEXT_FINALIZE: std::cell::Cell<Option<fn()>> = const { std::cell::Cell::new(None) };
}

/// A path whose lookup does not return, like one on a lost network volume.
#[cfg(test)]
static STALLED_LOOKUP: Mutex<Option<PathBuf>> = Mutex::new(None);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct FileState {
    blob: Option<String>,
    mode: Option<u32>,
    #[serde(default)]
    metadata: Option<FileMetadata>,
}

impl FileState {
    /// Legacy snapshots constrain bytes and mode but know nothing about metadata.
    /// This is directional matching, not equality: a modern snapshot still
    /// requires its recorded metadata to be present and unchanged. A new file
    /// leaves mode unset because the kernel derives it (umask, default ACL).
    fn matches(&self, actual: &Self) -> bool {
        self.blob == actual.blob
            && self.mode.is_none_or(|mode| actual.mode == Some(mode))
            && self
                .metadata
                .as_ref()
                .is_none_or(|metadata| actual.metadata.as_ref() == Some(metadata))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct FileMetadata {
    #[cfg(unix)]
    uid: u32,
    #[cfg(unix)]
    gid: u32,
    #[cfg(unix)]
    xattrs: BTreeMap<String, Vec<u8>>,
    // macOS stores its access-control list outside the named xattrs that
    // `xattrs` captures, so it needs its own capture/restore via the acl(3)
    // APIs. Empty means the file had no extended ACL. Text form (`acl_to_text`).
    #[cfg(target_os = "macos")]
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    acl: Vec<u8>,
    // Self-relative Windows security descriptor (owner and DACL). A file can carry a
    // stricter DACL than its parent; the atomic replace in `apply` must restore
    // it onto the staged sibling, which otherwise inherits the parent's.
    #[cfg(windows)]
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    security_descriptor: Vec<u8>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Checkpoint {
    info: RewindCheckpoint,
    before: BTreeMap<PathBuf, FileState>,
    #[serde(default)]
    blocked: BTreeSet<PathBuf>,
    #[serde(default)]
    boundary_message_id: Option<String>,
    #[serde(default)]
    input_message_id: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
struct ConversationBoundary {
    message_index: usize,
    boundary_message_id: Option<String>,
}

type PathLocks = Mutex<BTreeMap<PathBuf, Arc<tokio::sync::Mutex<()>>>>;

fn physical(path: &Path) -> PathBuf {
    #[cfg(test)]
    while STALLED_LOOKUP
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .as_deref()
        == Some(path)
    {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    fs::canonicalize(path).unwrap_or_else(|_| path.to_owned())
}

/// Shared with the editing tools, including batch subcalls and local clients.
pub async fn lock(path: &Path) -> tokio::sync::OwnedMutexGuard<()> {
    static LOCKS: OnceLock<PathLocks> = OnceLock::new();
    // The lookup can stall on its file system: not on a worker, and not while
    // every other edit waits for the registry.
    let key = crate::util::run_blocking_io(|| physical(path));
    let mutex = {
        let mut locks = LOCKS
            .get_or_init(Default::default)
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        locks.retain(|_, mutex| Arc::strong_count(mutex) > 1);
        locks.entry(key).or_default().clone()
    };
    mutex.lock_owned().await
}

pub async fn lock_all(
    paths: impl IntoIterator<Item = PathBuf>,
) -> Vec<tokio::sync::OwnedMutexGuard<()>> {
    let mut paths: Vec<_> =
        crate::util::run_blocking_io(|| paths.into_iter().map(|path| physical(&path)).collect());
    paths.sort();
    paths.dedup();
    let mut guards = Vec::with_capacity(paths.len());
    for path in paths {
        guards.push(lock(&path).await);
    }
    guards
}

#[derive(Clone, Serialize, Deserialize)]
struct Change {
    path: PathBuf,
    before: FileState,
    after: FileState,
}

#[derive(Clone, Serialize, Deserialize)]
struct ConversationCommit {
    session_id: String,
    message_index: usize,
    boundary_message_id: Option<String>,
}

fn conversation_saved(commit: &ConversationCommit) -> bool {
    crate::session::Session::load(&commit.session_id).is_ok_and(|session| {
        session.messages.len() == commit.message_index
            && session.messages.last().map(|message| message.id.clone())
                == commit.boundary_message_id
            && session.provider_session_id.is_none()
            && session.compaction.is_none()
    })
}

#[derive(Default, Serialize, Deserialize)]
struct History {
    checkpoints: Vec<Checkpoint>,
    #[serde(default)]
    conversation_boundaries: BTreeMap<String, ConversationBoundary>,
    expected: BTreeMap<PathBuf, FileState>,
    #[serde(default)]
    pending: Option<Change>,
    #[serde(default)]
    restoring: Vec<Change>,
    #[serde(default)]
    conversation_commit: Option<ConversationCommit>,
}

fn directory(session_id: &str) -> Result<PathBuf> {
    // Hash the ID rather than allowing a session identifier to escape the sidecar.
    let key = hex::encode(Sha256::digest(session_id.as_bytes()));
    Ok(crate::storage::jcode_dir()?
        .join("sessions/file-history")
        .join(key))
}

fn save(dir: &Path, history: &History) -> Result<()> {
    #[cfg(test)]
    if history.restoring.is_empty()
        && let Some(before) = FAIL_NEXT_FINALIZE.take()
    {
        before();
        anyhow::bail!("injected checkpoint finalization failure");
    }
    crate::storage::write_json_secret(&dir.join("history.json"), history)
}

/// Resolve the nearest existing parent to a physical identity. Parent aliases
/// such as macOS /var are harmless; the destination itself must be a regular
/// non-aliased file so restoration cannot overwrite a symlink target.
fn safe_path(path: &Path) -> Result<PathBuf> {
    let absolute = if path.is_absolute() {
        path.to_owned()
    } else {
        std::env::current_dir()?.join(path)
    };
    let parent = absolute.parent().context("File has no parent")?;
    let name = absolute.file_name().context("File has no name")?;
    fn physical_parent(path: &Path) -> Result<PathBuf> {
        match fs::canonicalize(path) {
            Ok(path) => Ok(path),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let parent = path.parent().context("Missing file parent")?;
                Ok(physical_parent(parent)?.join(path.file_name().context("Invalid parent")?))
            }
            Err(error) => Err(error.into()),
        }
    }
    let path = physical_parent(parent)?.join(name);
    match fs::symlink_metadata(&path) {
        Ok(meta) => {
            ensure!(
                !meta.file_type().is_symlink(),
                "Cannot checkpoint symlink: {}",
                path.display()
            );
            ensure!(
                meta.is_file(),
                "Cannot checkpoint non-regular file: {}",
                path.display()
            );
            #[cfg(any(unix, windows))]
            ensure!(
                single_link(&path, &meta)?,
                "Cannot checkpoint hardlinked file: {}",
                path.display()
            );
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
        Err(error) => return Err(error.into()),
    }
    Ok(path)
}

fn state(dir: &Path, path: &Path) -> Result<FileState> {
    ensure!(
        safe_path(path)? == path,
        "Tracked path identity changed: {}",
        path.display()
    );
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(FileState {
                blob: None,
                mode: None,
                metadata: None,
            });
        }
        Err(error) => return Err(error.into()),
    };
    let bytes = fs::read(path).with_context(|| format!("Capturing {}", path.display()))?;
    let blob = store_blob(dir, &bytes)?;
    #[cfg(unix)]
    let mode = {
        use std::os::unix::fs::PermissionsExt;
        Some(metadata.permissions().mode())
    };
    #[cfg(not(unix))]
    let mode = Some(u32::from(metadata.permissions().readonly()));
    #[cfg(unix)]
    let metadata_state = {
        use std::os::unix::fs::MetadataExt;
        Some(FileMetadata {
            uid: metadata.uid(),
            gid: metadata.gid(),
            xattrs: read_xattrs(path)?,
            #[cfg(target_os = "macos")]
            acl: read_acl(path)?,
        })
    };
    #[cfg(windows)]
    let metadata_state = Some(FileMetadata {
        security_descriptor: read_security_descriptor(path)?,
    });
    #[cfg(not(any(unix, windows)))]
    let metadata_state = None;
    Ok(FileState {
        blob: Some(blob),
        mode,
        metadata: metadata_state,
    })
}

fn store_blob(dir: &Path, bytes: &[u8]) -> Result<String> {
    let hash = hex::encode(Sha256::digest(bytes));
    let path = dir.join("blobs").join(&hash);
    if !path.exists() {
        crate::storage::ensure_dir(path.parent().unwrap())?;
        crate::storage::write_bytes(&path, bytes)?;
        crate::storage::harden_secret_file_permissions(&path);
    }
    Ok(hash)
}

#[cfg(unix)]
mod attributes;
mod rewind;
mod transactions;
#[cfg(unix)]
use attributes::*;
pub use transactions::*;

#[cfg(windows)]
#[path = "file_history_windows.rs"]
mod windows_metadata;
#[cfg(windows)]
use windows_metadata::{read_security_descriptor, write_security_descriptor};

fn bytes(dir: &Path, state: &FileState) -> Result<Option<Vec<u8>>> {
    let Some(hash) = &state.blob else {
        return Ok(None);
    };
    let data =
        fs::read(dir.join("blobs").join(hash)).context("Missing checkpoint file contents")?;
    ensure!(
        hex::encode(Sha256::digest(&data)) == *hash,
        "Corrupt checkpoint file contents"
    );
    Ok(Some(data))
}

fn sync_parent(path: &Path) -> Result<()> {
    #[cfg(unix)]
    if let Some(parent) = path.parent() {
        fs::File::open(parent)?.sync_all()?;
    }
    Ok(())
}

#[path = "file_history_apply.rs"]
mod apply_file;
use apply_file::apply;

#[path = "file_history_load.rs"]
mod history_load;
use history_load::{load, load_optional};

pub(crate) fn rewind_boundary_saved(session: &crate::session::Session) -> bool {
    crate::session::Session::load(&session.id).is_ok_and(|saved| {
        saved.updated_at == session.updated_at
            && saved
                .messages
                .iter()
                .map(|message| &message.id)
                .eq(session.messages.iter().map(|message| &message.id))
            && saved.provider_session_id.is_none()
            && saved.compaction.is_none()
    })
}

fn reachable(session: &crate::session::Session, checkpoint: &Checkpoint) -> bool {
    let boundary = checkpoint.info.message_index;
    let anchor = boundary
        .checked_sub(1)
        .and_then(|index| session.messages.get(index))
        .map(|message| &message.id);
    boundary < session.messages.len()
        && anchor == checkpoint.boundary_message_id.as_ref()
        && checkpoint.input_message_id.as_ref().is_some_and(|id| {
            session.messages.iter().skip(boundary).any(|message| {
                &message.id == id && crate::session::is_authentic_user_prompt(message)
            })
        })
}

fn retain_before(history: &mut History, boundary: usize) {
    history
        .checkpoints
        .retain(|checkpoint| checkpoint.info.message_index < boundary);
    history
        .conversation_boundaries
        .retain(|_, saved| saved.message_index < boundary);
}

#[cfg(test)]
#[path = "file_history_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "file_history_listing_tests.rs"]
mod listing_tests;

#[cfg(all(test, windows))]
#[path = "file_history_windows_owner_tests.rs"]
mod windows_owner_tests;

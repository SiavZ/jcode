// Purpose: Publish and hydrate an advisory account snapshot for a local daemon socket.
// Invariants: Validate ownership, generation, age and size before updating the remote mirror.
// Outbound module/file tree:
// crates/jcode-base/src/usage/startup_snapshot.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/platform.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/usage/remote_accounts.rs
// ├── crates/jcode-base/src/usage/startup_snapshot/tests.rs
// ├── crates/jcode-base/src/usage/startup_snapshot_sizing_tests.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-sys/src/unix.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: hex [runtime]
// ├── external: libc [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// ├── external: sha2 [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/usage/startup_snapshot.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-base/src/usage/startup_snapshot/tests.rs
// └── crates/jcode-base/src/usage/startup_snapshot_sizing_tests.rs
//! Best-effort, local-only first-paint quota hints published by the daemon.
//! This file is advisory, never an authentication or account-routing source.

use jcode_protocol::AccountUsageSnapshot;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const SCHEMA: u32 = 1;
const MAX_BYTES: u64 = 64 * 1024;
// Allow normal 30-second refresh phase skew and worker latency, but never
// resurrect an old daemon snapshot just because a client read it recently.
const MAX_AGE: Duration = Duration::from_secs(90);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct SocketIdentity {
    device: u64,
    inode: u64,
    changed_secs: i64,
    changed_nanos: i64,
}

#[derive(Serialize, Deserialize)]
struct Snapshot {
    schema: u32,
    socket: PathBuf,
    identity: SocketIdentity,
    instance_id: String,
    pid: u32,
    published_ms: u64,
    anthropic: Vec<AccountUsageSnapshot>,
    openai: Vec<AccountUsageSnapshot>,
}

/// Publisher bound to the actual listening socket, not an ambient override.
#[derive(Clone)]
pub struct AccountUsageStartupPublisher {
    socket: PathBuf,
    path: PathBuf,
    identity: SocketIdentity,
    instance_id: String,
}

fn now_ms() -> Option<u64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_millis()
        .try_into()
        .ok()
}

fn normalized_socket(socket: &Path) -> Option<PathBuf> {
    let absolute = if socket.is_absolute() {
        socket.to_path_buf()
    } else {
        std::env::current_dir().ok()?.join(socket)
    };
    // Match server socket ownership semantics: resolve the parent, not a
    // symlink in the last component (bind replaces that component).
    Some(
        std::fs::canonicalize(absolute.parent()?)
            .ok()?
            .join(absolute.file_name()?),
    )
}

fn cache_path(socket: &Path) -> PathBuf {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(socket.as_os_str().as_encoded_bytes());
    crate::storage::runtime_dir()
        .join("jcode-usage")
        .join(format!("{}.json", hex::encode(digest)))
}

#[cfg(unix)]
fn socket_identity(socket: &Path) -> Option<SocketIdentity> {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    let metadata = std::fs::symlink_metadata(socket).ok()?;
    if !metadata.file_type().is_socket() || metadata.uid() != jcode_sys::geteuid() {
        return None;
    }
    Some(SocketIdentity {
        device: metadata.dev(),
        inode: metadata.ino(),
        changed_secs: metadata.ctime(),
        changed_nanos: metadata.ctime_nsec(),
    })
}

#[cfg(not(unix))]
fn socket_identity(_socket: &Path) -> Option<SocketIdentity> {
    None
}

/// Count the complete compact JSON representation without retaining its bytes.
/// Keep serialization fallible, including non-UTF-8 socket path errors.
fn serialized_byte_len(value: &impl Serialize) -> serde_json::Result<u64> {
    struct Counter(u64);
    impl std::io::Write for Counter {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.write_all(bytes)?;
            Ok(bytes.len())
        }

        fn write_all(&mut self, bytes: &[u8]) -> std::io::Result<()> {
            self.0 = self
                .0
                .checked_add(bytes.len() as u64)
                .ok_or_else(|| std::io::Error::other("serialized snapshot length overflow"))?;
            Ok(())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut counter = Counter(0);
    serde_json::to_writer(&mut counter, value)?;
    Ok(counter.0)
}

impl AccountUsageStartupPublisher {
    pub fn new(socket: &Path, instance_id: &str) -> Option<Self> {
        let socket = normalized_socket(socket)?;
        let identity = socket_identity(&socket)?;
        Some(Self {
            path: cache_path(&socket),
            socket,
            identity,
            instance_id: instance_id.to_string(),
        })
    }

    /// Only called after a completed daemon cache update. No endpoint access.
    pub fn publish(
        &self,
        anthropic: &[AccountUsageSnapshot],
        openai: &[AccountUsageSnapshot],
    ) -> anyhow::Result<()> {
        if socket_identity(&self.socket).as_ref() != Some(&self.identity) {
            return Ok(());
        }
        let Some(published_ms) = now_ms() else {
            return Ok(());
        };
        let strip_email = |accounts: &[AccountUsageSnapshot]| {
            accounts
                .iter()
                .cloned()
                .map(|mut account| {
                    account.email = None;
                    account
                })
                .collect()
        };
        let snapshot = Snapshot {
            schema: SCHEMA,
            socket: self.socket.clone(),
            identity: self.identity.clone(),
            instance_id: self.instance_id.clone(),
            pid: std::process::id(),
            published_ms,
            anthropic: strip_email(anthropic),
            openai: strip_email(openai),
        };
        if serialized_byte_len(&snapshot)? > MAX_BYTES {
            return Ok(());
        }
        // Private directory and private atomic replacement. Quotas and labels
        // are not credentials, but are still private account metadata.
        crate::storage::write_json_secret(&self.path, &snapshot)
    }
}

#[cfg(unix)]
fn read_private(path: &Path) -> Option<Vec<u8>> {
    use std::io::Read;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let uid = jcode_sys::geteuid();
    let parent = std::fs::symlink_metadata(path.parent()?).ok()?;
    if !parent.is_dir() || parent.uid() != uid || parent.mode() & 0o077 != 0 {
        return None;
    }
    // Do not follow symlinks or block on a substituted FIFO/device.
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    let metadata = file.metadata().ok()?;
    if !metadata.is_file()
        || metadata.uid() != uid
        || metadata.mode() & 0o077 != 0
        || metadata.len() > MAX_BYTES
    {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= MAX_BYTES).then_some(bytes)
}

#[cfg(not(unix))]
fn read_private(_path: &Path) -> Option<Vec<u8>> {
    None
}

fn snapshot_age(
    snapshot: &Snapshot,
    socket: &Path,
    identity: &SocketIdentity,
    now: u64,
) -> Option<Duration> {
    if snapshot.schema != SCHEMA
        || snapshot.socket != socket
        || &snapshot.identity != identity
        || snapshot.instance_id.is_empty()
        || snapshot.pid == 0
        || !crate::platform::is_process_running(snapshot.pid)
    {
        return None;
    }
    let age = Duration::from_millis(now.checked_sub(snapshot.published_ms)?);
    (age <= MAX_AGE).then_some(age)
}

/// Import a small private file before first paint. Missing/old/wrong-host data
/// stays unknown. Callers must skip this entirely for SSH-forwarded sockets.
/// Returns true only when an actual (possibly empty) snapshot was imported.
pub fn hydrate_remote_account_usage(socket: &Path) -> bool {
    let generation = super::remote_accounts::remote_account_usage_generation();
    hydrate_remote_account_usage_for_generation(socket, generation)
}

/// Read a startup hint off the async connection path. A live daemon reply or
/// another connection reset invalidates the generation while disk I/O runs.
pub fn hydrate_remote_account_usage_for_generation(socket: &Path, generation: u64) -> bool {
    let Some(socket) = normalized_socket(socket) else {
        return false;
    };
    let Some((snapshot, age)) = read_snapshot(&socket, &cache_path(&socket)) else {
        return false;
    };
    super::remote_accounts::import_remote_account_usage(
        generation,
        snapshot.anthropic,
        snapshot.openai,
        age,
    )
}

fn read_snapshot(socket: &Path, path: &Path) -> Option<(Snapshot, Duration)> {
    let identity = socket_identity(socket)?;
    let bytes = read_private(path)?;
    let mut snapshot = serde_json::from_slice::<Snapshot>(&bytes).ok()?;
    let now = now_ms()?;
    let age = snapshot_age(&snapshot, socket, &identity, now)?;
    if socket_identity(socket).as_ref() != Some(&identity) {
        return None;
    }
    discard_expired_windows(&mut snapshot.anthropic, now);
    discard_expired_windows(&mut snapshot.openai, now);
    Some((snapshot, age))
}

fn discard_expired_windows(accounts: &mut [AccountUsageSnapshot], now_ms: u64) {
    for account in accounts {
        account.additional_windows.retain(|window| {
            !window
                .resets_at
                .as_deref()
                .and_then(|reset| match chrono::DateTime::parse_from_rfc3339(reset) {
                    Ok(reset) => Some(reset),
                    Err(error) => {
                        crate::logging::debug(&format!(
                            "Keeping usage window with invalid reset timestamp: {error}"
                        ));
                        None
                    }
                })
                .is_some_and(|reset| i128::from(reset.timestamp_millis()) <= i128::from(now_ms))
        });
        let expired = account
            .resets_at
            .as_deref()
            .and_then(|reset| chrono::DateTime::parse_from_rfc3339(reset).ok())
            .is_some_and(|reset| i128::from(reset.timestamp_millis()) <= i128::from(now_ms));
        if expired {
            // Conservatively invalidate the pair, including legacy snapshots.
            account.five_hour_resets_at = None;
            account.seven_day_resets_at = None;
            account.five_hour_ratio = None;
            account.seven_day_ratio = None;
            account.exhausted = false;
            account.resets_at = None;
        }
    }
}

#[cfg(test)]
#[path = "startup_snapshot_sizing_tests.rs"]
mod sizing_tests;

#[cfg(all(test, unix))]
mod tests;

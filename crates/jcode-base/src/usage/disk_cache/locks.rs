// Purpose: Serialize quota map updates and coordinate per-credential probes across processes.
// Invariants: Keep locks on separate inodes and wait asynchronously when another probe owns the account.
// Outbound module/file tree:
// crates/jcode-base/src/usage/disk_cache/locks.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [runtime]
// ├── external: hex [runtime]
// ├── external: sha2 [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/usage/disk_cache/locks.rs
// ├── crates/jcode-base/src/usage/disk_cache.rs
// ├── crates/jcode-base/src/usage/disk_cache/transfer.rs
// ├── crates/jcode-base/src/usage/flight.rs
// ├── crates/jcode-base/src/usage/flight_tests.rs
// └── crates/jcode-base/src/usage/openai_reset/automatic.rs
use sha2::{Digest, Sha256};
use std::fs::{File, OpenOptions};
use std::path::Path;
use std::time::Duration;

fn open_lock(path: &Path) -> std::io::Result<File> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut options = OpenOptions::new();
    options.create(true).read(true).write(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

/// The lock inode is separate from the JSON file, which atomic writes replace.
/// Never delete lock files: a second inode would permit concurrent owners.
pub(super) fn map_lock(path: &Path) -> std::io::Result<File> {
    let lock = open_lock(&path.with_extension("lock"))?;
    lock.lock()?;
    Ok(lock)
}

/// Hold across the cache recheck and HTTP request. Closing the file releases the
/// lock on cancellation or process exit. Contention never blocks a Tokio worker.
pub(in crate::usage) async fn lock_probe(key: &str) -> anyhow::Result<File> {
    let root = crate::storage::jcode_dir()?;
    let name = hex::encode(Sha256::digest(key.as_bytes()));
    let lock = open_lock(
        &root
            .join("anthropic_usage_locks")
            .join(format!("{name}.lock")),
    )?;
    loop {
        match lock.try_lock() {
            Ok(()) => return Ok(lock),
            Err(std::fs::TryLockError::WouldBlock) => {
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
            Err(std::fs::TryLockError::Error(error)) => return Err(error.into()),
        }
    }
}

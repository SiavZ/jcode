// Purpose: Open private files, atomically replace shared state and acquire exclusive file locks.
// Invariants: Use restrictive Unix creation permissions and separate bounded acquisition from blocking background replay.
// Outbound module/file tree:
// crates/jcode-telemetry-core/src/private_file.rs
// ├── crates/jcode-logging/src/lib.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-telemetry-core/src/private_file.rs
// ├── crates/jcode-telemetry-core/src/concurrency.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── crates/jcode-telemetry-core/src/state_support.rs
// └── crates/jcode-telemetry-core/src/usage_outbox.rs
use std::fs::{File, OpenOptions, TryLockError};
use std::io::{self, Write};
use std::path::Path;
use std::time::{Duration, Instant};

pub(super) fn atomic_private_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let temporary = path.with_extension("pending");
    let mut file = private_file(&temporary, false)?;
    file.set_len(0)?;
    file.write_all(bytes)?;
    drop(file);
    std::fs::rename(temporary, path)
}

pub(super) fn private_file(path: &Path, create_new: bool) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(true);
    if create_new {
        options.create_new(true);
    } else {
        options.create(true).truncate(false);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

pub(super) struct FileLock(File);

impl Drop for FileLock {
    fn drop(&mut self) {
        if let Err(err) = self.0.unlock() {
            jcode_logging::warn(&format!("failed to release telemetry file lock: {err}"));
        }
    }
}

/// Waits in the kernel for the lock instead of polling. Only for background
/// threads that may wait as long as the current holder needs: `lock_path`
/// retries every 2ms, which costs hundreds of wakeups per second in every
/// process that queues behind one slow holder.
pub(super) fn lock_path_blocking(path: &Path) -> io::Result<FileLock> {
    let file = private_file(path, false)?;
    file.lock()?;
    Ok(FileLock(file))
}

pub(super) fn lock_path(path: &Path) -> io::Result<FileLock> {
    let file = private_file(path, false)?;
    let started = Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(FileLock(file)),
            Err(TryLockError::WouldBlock) if started.elapsed() < Duration::from_secs(2) => {
                std::thread::sleep(Duration::from_millis(2));
            }
            Err(TryLockError::WouldBlock) => {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "concurrency registry busy",
                ));
            }
            Err(TryLockError::Error(error)) => return Err(error),
        }
    }
}

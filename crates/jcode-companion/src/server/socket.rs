// Purpose: Bind the companion socket, replace a stale one and remove it on shutdown.
// Invariants: A live companion keeps its socket and only the same socket file is ever removed.
// Outbound module/file tree:
// crates/jcode-companion/src/server/socket.rs
// ├── crates/jcode-transport/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-companion/src/server/socket.rs
// └── crates/jcode-companion/src/server.rs
use anyhow::{Context, Result};
use std::path::Path;
#[cfg(unix)]
use std::time::Duration;

pub(super) struct Binding {
    pub(super) listener: jcode_transport::Listener,
    #[cfg(unix)]
    pub(super) identity: (u64, u64),
}

/// Serialize check/unlink and bind/identify across concurrent companions. The
/// lock is advisory, held only while changing the entry, never while serving.
#[cfg(unix)]
pub(super) fn lock_socket_dir(path: &Path) -> Result<std::fs::File> {
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let lock = std::fs::File::open(dir)?;
    lock.try_lock().context("companion socket directory busy")?;
    Ok(lock)
}

/// The listener fd and its filesystem entry can have different inodes. Track
/// the entry itself, without following a symlink installed in its place.
#[cfg(unix)]
pub(super) fn socket_identity(path: &Path) -> std::io::Result<Option<(u64, u64)>> {
    use std::io::ErrorKind;
    use std::os::unix::fs::{FileTypeExt, MetadataExt};

    match std::fs::symlink_metadata(path) {
        Ok(meta) => Ok(meta
            .file_type()
            .is_socket()
            .then_some((meta.dev(), meta.ino()))),
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => Ok(None),
        Err(e) => Err(e),
    }
}

#[cfg(unix)]
pub(super) fn remove_if_same_socket(path: &Path, original: (u64, u64)) -> std::io::Result<()> {
    match socket_identity(path)? {
        Some(current) if current == original => std::fs::remove_file(path),
        _ => Ok(()),
    }
}

pub(super) async fn bind(path: &Path) -> Result<Binding> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).with_context(|| {
            format!(
                "failed to create companion socket directory {}",
                parent.display()
            )
        })?;
    }
    #[cfg(unix)]
    let _lock = lock_socket_dir(path)?;
    #[cfg(unix)]
    if let Ok(original) = std::fs::symlink_metadata(path) {
        use std::os::unix::fs::{FileTypeExt, MetadataExt};
        anyhow::ensure!(
            original.file_type().is_socket(),
            "{} is not a socket",
            path.display()
        );
        // A successful connection proves liveness even when serving Status is slow.
        match tokio::time::timeout(
            Duration::from_millis(500),
            jcode_transport::Stream::connect(path),
        )
        .await
        {
            // The directory lock serializes stale cleanup so two starters cannot
            // both pass the inode check and unlink each other's replacement.
            Ok(Err(err)) if err.kind() == std::io::ErrorKind::ConnectionRefused => {
                remove_if_same_socket(path, (original.dev(), original.ino()))?;
            }
            Ok(Err(err)) if err.kind() == std::io::ErrorKind::NotFound => {}
            Ok(Err(err)) => return Err(err).context("failed to check companion socket"),
            _ => anyhow::bail!("jcode companion is already running ({})", path.display()),
        }
    }
    #[cfg(windows)]
    if jcode_transport::is_socket_path(path) {
        anyhow::bail!("jcode companion is already running ({})", path.display());
    }
    let listener = jcode_transport::Listener::bind(path)
        .with_context(|| format!("failed to bind {}", path.display()))?;
    Ok(Binding {
        listener,
        #[cfg(unix)]
        identity: socket_identity(path)?.context("companion socket disappeared at bind")?,
    })
}

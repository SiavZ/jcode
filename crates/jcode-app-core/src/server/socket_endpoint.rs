// Purpose: Resolve main and debug socket paths, compare shared identity and connect to a daemon.
// Invariants: Canonicalize the parent only and preserve the socket path when a connection is refused.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/socket_endpoint.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/transport/mod.rs
// ├── crates/jcode-base/src/util.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: libc [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/socket_endpoint.rs
// ├── crates/jcode-app-core/src/server/client_api.rs
// ├── crates/jcode-app-core/src/server/reload.rs
// ├── crates/jcode-app-core/src/server/reload_state.rs
// ├── crates/jcode-app-core/src/server/server_name_config.rs
// ├── crates/jcode-app-core/src/server/socket.rs
// ├── crates/jcode-app-core/src/server/socket_start.rs
// └── crates/jcode-app-core/src/server/socket_tests.rs
use crate::transport::Stream;
use anyhow::Result;
use std::path::PathBuf;
pub fn socket_path() -> PathBuf {
    if let Some(custom) = jcode_env::var_os("JCODE_SOCKET") {
        return PathBuf::from(custom);
    }
    default_socket_path()
}

/// The shared-daemon socket for this runtime dir, ignoring any
/// `--socket`/`JCODE_SOCKET` override.
pub fn default_socket_path() -> PathBuf {
    crate::storage::runtime_dir().join("jcode.sock")
}

/// Resolve a socket path to a comparable identity: absolute, with its parent
/// directory's symlinks collapsed.
///
/// `JCODE_SOCKET` carries a user-supplied *spelling*, and several spellings
/// name the same socket: `jcode.sock` relative to the runtime dir, a path
/// through a symlinked parent, a `..` segment. Comparing spellings would call
/// those "custom" and hand the shared socket to a process-scoped server that
/// then takes it down with the run, disconnecting every other client.
///
/// Only the *parent* is resolved; the final component is kept as written, even
/// when it currently exists as a symlink to another socket. Binding always
/// unlinks and recreates that last component (see `Server::run`), so the
/// socket a server ends up owning is the one named here: not whatever the
/// name happened to point at beforehand. Following the final link would pin
/// the daemon lock to the old target and then publish a different socket,
/// locking a path nobody is listening on (review of #1768, finding 2).
///
/// Falls back to the plain absolute path when the parent is absent too: two
/// absent paths still compare consistently with each other.
pub(super) fn resolved_socket_identity(path: &std::path::Path) -> PathBuf {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    };

    match (absolute.parent(), absolute.file_name()) {
        (Some(parent), Some(file_name)) => match std::fs::canonicalize(parent) {
            Ok(canonical_parent) => canonical_parent.join(file_name),
            Err(_) => absolute,
        },
        _ => absolute,
    }
}

/// True when `path` is the shared daemon socket for this runtime dir, however
/// it happens to be spelled.
pub fn is_shared_socket(path: &std::path::Path) -> bool {
    resolved_socket_identity(path) == resolved_socket_identity(&default_socket_path())
}

/// True when `--socket`/`JCODE_SOCKET` points somewhere other than the shared
/// daemon socket for this runtime dir.
///
/// A custom socket means "this process wants its own server", which is what
/// lets an isolated server be started for it without disturbing the shared
/// daemon (issue #1748).
pub fn socket_path_is_custom() -> bool {
    !is_shared_socket(&socket_path())
}

/// Debug socket path for testing/introspection
/// Derived from main socket path
pub fn debug_socket_path() -> PathBuf {
    crate::transport::debug_socket_path(&socket_path())
}

/// Connect to a socket path.
///
/// Do not unlink the path on connection-refused here. A client-side cleanup can
/// strand a live daemon behind an unlinked Unix socket pathname, leaving the
/// process running with the daemon lock held while new clients can no longer
/// discover or connect to it.
pub async fn connect_socket(path: &std::path::Path) -> Result<Stream> {
    match Stream::connect(path).await {
        Ok(stream) => Ok(stream),
        Err(err) if err.kind() == std::io::ErrorKind::ConnectionRefused && path.exists() => {
            Err(anyhow::Error::new(err).context(format!(
                "Socket exists but refused the connection at {}. Retry, or remove it after confirming no jcode server is running.",
                path.display()
            )))
        }
        Err(err) if err.raw_os_error() == Some(libc::EMFILE) => Err(anyhow::anyhow!(
            "{} ({})",
            err,
            crate::util::process_fd_diagnostic_snapshot()
        )),
        Err(err) => Err(err.into()),
    }
}

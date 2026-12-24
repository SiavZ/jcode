// Purpose: Expose the native IPC transport and derive its companion debug endpoint.
// Invariants: Only a final .sock changes suffix placement. Path bytes survive without UTF-8 conversion.
// Outbound module/file tree:
// crates/jcode-transport/src/lib.rs
// ├── crates/jcode-transport/src/unix.rs
// ├── crates/jcode-transport/src/windows.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-transport/src/lib.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests/session_metadata.rs
// ├── crates/jcode-base/src/companion_client.rs
// ├── crates/jcode-base/src/transport/mod.rs
// ├── crates/jcode-companion/src/server.rs
// ├── crates/jcode-companion/src/server/socket.rs
// ├── crates/jcode-companion/src/server/tests.rs
// ├── crates/jcode-harness-api-server/src/connection.rs
// ├── crates/jcode-harness-api-server/src/lib.rs
// ├── crates/jcode-harness-api-server/src/probes.rs
// ├── crates/jcode-sdk/src/auth.rs
// ├── crates/jcode-sdk/src/client.rs
// ├── crates/jcode-sdk/src/launch/shared.rs
// ├── crates/jcode-transport/tests/windows_sync_duplex.rs
// ├── crates/jcode-transport/tests/windows_sync_recovery.rs
// └── crates/jcode-tui/src/tui/app/state_ui_debug_socket.rs
#![deny(unsafe_code)]
//! Local IPC transport, one API across platforms.
//!
//! A Unix socket on Unix, a named pipe on Windows, both exposed as `Listener`
//! and `Stream` with the same shape as `tokio::net::Unix*`. Callers write one
//! code path and get the platform's native mechanism.
//!
//! This lives in its own crate so the harness API bridge can use it without
//! depending on `jcode-base`. The bridge is deliberately free of the
//! application foundation, and the alternative was duplicating 450 lines of
//! named pipe handling into it.

#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub use unix::*;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;

/// Insert -debug before a final .sock, or append it to a custom name.
/// This keeps the pairs for `foo` and `foo.sock` distinct.
pub fn debug_socket_path(main: &std::path::Path) -> std::path::PathBuf {
    let (mut path, suffix) = if main.extension().is_some_and(|ext| ext == "sock") {
        (main.with_extension(""), "-debug.sock")
    } else {
        (main.to_path_buf(), "-debug")
    };
    path.as_mut_os_string().push(suffix);
    path
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn only_a_final_sock_extension_is_special() {
        for (main, debug) in [
            ("jcode.sock", "jcode-debug.sock"),
            ("dir.sock/a.sock.sock", "dir.sock/a.sock-debug.sock"),
            ("dir.sock/a.sock.ipc", "dir.sock/a.sock.ipc-debug"),
            ("daemon", "daemon-debug"),
            ("daemon-debug.sock", "daemon-debug-debug.sock"),
        ] {
            assert_eq!(debug_socket_path(Path::new(main)), Path::new(debug));
        }
    }

    #[cfg(unix)]
    #[test]
    fn debug_socket_preserves_non_utf8_names() {
        use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
        let main = Path::new(OsStr::from_bytes(b"dir/\xff.sock"));
        assert_eq!(
            debug_socket_path(main).as_os_str().as_bytes(),
            b"dir/\xff-debug.sock"
        );
    }
}

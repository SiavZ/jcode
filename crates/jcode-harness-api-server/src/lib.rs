// Purpose: Serve versioned clients over the local transport or Unix standard streams.
// Invariants: Lock before removing a stale Unix socket, restrict it to its owner and isolate each client connection.
// Outbound module/file tree:
// crates/jcode-harness-api-server/src/lib.rs
// ├── crates/jcode-harness-api-server/src/allocator.rs
// ├── crates/jcode-harness-api-server/src/background_progress.rs
// ├── crates/jcode-harness-api-server/src/connection.rs
// ├── crates/jcode-harness-api-server/src/fragmented_reply_tests.rs
// ├── crates/jcode-harness-api-server/src/framing.rs
// ├── crates/jcode-harness-api-server/src/framing_tests.rs
// ├── crates/jcode-harness-api-server/src/probes.rs
// ├── crates/jcode-harness-api-server/src/public_acceptance_tests.rs
// ├── crates/jcode-harness-api-server/src/runtime_command_compat_tests.rs
// ├── crates/jcode-harness-api-server/src/session_presence_tests.rs
// ├── crates/jcode-harness-api-server/src/stdio_tests.rs
// ├── crates/jcode-harness-api-server/src/test_paths.rs
// ├── crates/jcode-harness-api-server/src/timing.rs
// ├── crates/jcode-harness-api-server/src/translate.rs
// ├── crates/jcode-harness-api/src/lib.rs
// ├── crates/jcode-harness-api/src/sockets.rs
// ├── crates/jcode-sys/src/unix_fs.rs
// ├── crates/jcode-transport/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: libc [runtime]
// ├── external: serde_json [test]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-harness-api-server/src/lib.rs
// ├── crates/jcode-harness-api-server/src/bin/bridge.rs
// ├── crates/jcode-harness-api-server/src/fragmented_reply_tests.rs
// ├── crates/jcode-harness-api-server/src/public_acceptance_tests.rs
// ├── crates/jcode-harness-api-server/src/runtime_command_compat_tests.rs
// ├── crates/jcode-harness-api-server/src/stdio_tests.rs
// └── src/cli/dispatch/api_bridge.rs
//! Harness API bridge: exposes the stable versioned harness API on its own
//! Unix socket and translates to the internal (legacy) jcode protocol.
//!
//! Architecture (milestone 2 of docs/HARNESS_API_AND_DESKTOP_REWRITE.md):
//! - Listens on `~/.jcode/jcode-api.sock` (or `JCODE_API_SOCKET`).
//! - For each API client, dials the legacy daemon socket (`JCODE_SOCKET` or
//!   `~/.jcode/jcode.sock`) and speaks `subscribe`/`message`/... on its
//!   behalf.
//! - Translation is JSON-to-JSON so this crate does not depend on the heavy
//!   internal protocol types and cannot be broken by additive internal
//!   changes.
//!
//! This keeps the daemon untouched while the API surface stabilizes. Once
//! proven, the same translation can move in-process behind a `hello` sniff on
//! the main socket.
// Tests hold the std env/home serialization lock across awaits on purpose.
#![cfg_attr(test, allow(clippy::await_holding_lock))]

pub mod allocator;
pub mod background_progress;
pub mod timing;
pub mod translate;

#[cfg(all(test, unix))]
mod session_presence_tests;
#[cfg(all(test, unix))]
mod stdio_tests;
#[cfg(test)]
mod test_paths;

mod connection;
mod framing;
mod probes;

use anyhow::{Context, Result};
use connection::run_bridge_stream_inner;
#[cfg(test)]
use framing::{MAX_FRAME_BYTES, read_frame, read_frame_bytes, write_json_line};
#[cfg(all(test, unix))]
use jcode_harness_api::{API_VERSION_MAJOR, ApiEvent, ErrorCode, ServerFrame};
#[cfg(all(test, unix))]
use probes::{DaemonUserConnections, daemon_user_connections};
#[cfg(all(test, unix))]
use serde_json::Value;
use std::path::PathBuf;
#[cfg(test)]
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
// Unix sockets on Unix, named pipes on Windows, one API. Without this the
// bridge simply did not compile for Windows, so the SDK could not run there at
// all.
use jcode_transport::{Listener, Stream};

// Socket paths live in `jcode-harness-api` so clients and the bridge can never
// resolve different directories (they once did, and the desktop app could not
// connect as a result).
pub use jcode_harness_api::{api_socket_path, legacy_socket_path};

/// Run the bridge accept loop forever.
#[cfg(unix)]
pub(crate) struct InstanceLock {
    _file: std::fs::File,
    path: PathBuf,
}

#[cfg(unix)]
impl Drop for InstanceLock {
    fn drop(&mut self) {
        // Best effort: the flock is released by the fd close regardless, and a
        // leftover empty lock file is harmless (the next bridge re-locks it).
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Take the exclusive bridge lock beside the API socket, or report that a live
/// bridge already holds it. `flock` is released by the kernel when the holder
/// dies, so a crashed bridge never wedges the next one out.
#[cfg(unix)]
pub(crate) fn single_instance_lock(api_socket: &std::path::Path) -> Result<Option<InstanceLock>> {
    let path = api_socket.with_extension("lock");
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("create bridge lock directory {}", parent.display()))?;
    }
    let file = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(&path)
        .with_context(|| format!("open bridge lock {}", path.display()))?;
    let taken = jcode_sys::flock(&file, libc::LOCK_EX | libc::LOCK_NB).is_ok();
    Ok(taken.then_some(InstanceLock { _file: file, path }))
}

pub async fn run_bridge(api_socket: PathBuf, legacy_socket: PathBuf) -> Result<()> {
    // Only one bridge may own the socket.
    //
    // This is the fix for clients seeing "disconnected: harness API stream
    // closed" at random: every desktop client spawned a bridge on demand, and
    // each new bridge unlinked the live socket and bound its own. The older
    // bridges kept running with their connected clients, but the *pathname*
    // now pointed at the newest one, and each reconnect churned the same way.
    // Whoever lost the race had its clients dropped. Refusing to start when a
    // live bridge holds the lock makes on-demand spawning idempotent, which is
    // what every caller already assumes.
    #[cfg(unix)]
    let _lock = match single_instance_lock(&api_socket)? {
        Some(lock) => lock,
        None => {
            eprintln!(
                "harness API bridge: another bridge already owns {}; exiting",
                api_socket.display()
            );
            return Ok(());
        }
    };
    // A stale socket file blocks bind on Unix. On Windows there is no file to
    // remove: the pipe namespace is not the filesystem. Safe to unlink here
    // only because we hold the exclusive lock above, so no live bridge owns it.
    #[cfg(unix)]
    match std::fs::remove_file(&api_socket) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error).context("remove stale API socket"),
    }
    if let Some(parent) = api_socket.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("create API socket directory {}", parent.display()))?;
    }
    // `mut` only on Windows: the named-pipe listener republishes a pipe
    // instance on every accept, so accepting takes `&mut self`. Unix's
    // UnixListener::accept takes `&self`, and an unconditional `mut` there is
    // an unused_mut warning, so the binding is declared per platform rather
    // than warning on every build.
    #[cfg(windows)]
    let mut listener = Listener::bind(&api_socket)
        .with_context(|| format!("bind API socket {}", api_socket.display()))?;
    #[cfg(unix)]
    let listener = Listener::bind(&api_socket)
        .with_context(|| format!("bind API socket {}", api_socket.display()))?;
    // Restrict the socket to its owner, matching the daemon socket it fronts.
    //
    // Without this the bridge widens access to everything behind it: the
    // daemon socket is 0600, but a default-umask bind here produced 0755, so
    // any local user could drive sessions, read transcripts, and spend the
    // owner's provider tokens. A bridge must never be more permissive than
    // the thing it bridges to.
    //
    // Unix only: a Windows named pipe carries an ACL rather than a file mode,
    // and the transport applies it when publishing the pipe.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&api_socket, std::fs::Permissions::from_mode(0o600))
            .with_context(|| format!("restrict API socket {}", api_socket.display()))?;
    }
    eprintln!(
        "harness API bridge: listening on {} -> {}",
        api_socket.display(),
        legacy_socket.display()
    );
    loop {
        let (stream, _) = listener.accept().await?;
        let legacy = legacy_socket.clone();
        tokio::spawn(async move {
            if let Err(error) = handle_api_client(stream, legacy).await {
                eprintln!("harness API bridge: client ended: {error:#}");
            }
            // A closed client drops its translation state and buffers.
            allocator::trim();
        });
    }
}

async fn handle_api_client(stream: Stream, legacy_socket: PathBuf) -> Result<()> {
    let (read_half, write_half) = stream.into_split();
    run_bridge_stream(read_half, write_half, legacy_socket).await
}

/// Serve the process's stdin/stdout as one API connection.
///
/// Read stdin on a plain thread, not Tokio's blocking pool: Tokio stdin cannot
/// be cancelled and otherwise prevents process exit when the daemon disconnects
/// while SSH still holds stdin open. This entrypoint is for a CLI process only.
#[cfg(unix)]
pub async fn run_bridge_stdio(legacy_socket: PathBuf) -> Result<()> {
    run_bridge_stdio_with_cleanup(legacy_socket, false).await
}

#[cfg(unix)]
pub async fn run_bridge_stdio_with_cleanup(
    legacy_socket: PathBuf,
    cleanup_on_eof: bool,
) -> Result<()> {
    let (input, mut writer) = std::os::unix::net::UnixStream::pair()?;
    input.set_nonblocking(true)?;
    let input = tokio::net::UnixStream::from_std(input)?;
    std::thread::Builder::new()
        .name("api-stdin".into())
        .spawn(move || {
            let _ = std::io::copy(&mut std::io::stdin().lock(), &mut writer);
            let _ = writer.shutdown(std::net::Shutdown::Write);
        })?;
    let mode = if cleanup_on_eof {
        BridgeMode::CleanupOnEof
    } else {
        BridgeMode::Standard
    };
    run_bridge_stream_inner(input, tokio::io::stdout(), legacy_socket, mode).await
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BridgeMode {
    Standard,
    CleanupOnEof,
    LiveHandoff,
}

/// Serve one stable API connection over a duplex byte stream, including SSH
/// stdio. No API listener or filesystem socket is created for this connection.
pub async fn run_bridge_stream<R, W>(
    read_half: R,
    write_half: W,
    legacy_socket: PathBuf,
) -> Result<()>
where
    R: tokio::io::AsyncRead + Unpin,
    W: tokio::io::AsyncWrite + Unpin,
{
    run_bridge_stream_inner(read_half, write_half, legacy_socket, BridgeMode::Standard).await
}

/// An embedded observer joining a live terminal session. Unlike a regular
/// attach, reusing the socket path must not revive a saved chat on disk.
pub async fn run_live_bridge_stream<R, W>(
    read_half: R,
    write_half: W,
    legacy_socket: PathBuf,
) -> Result<()>
where
    R: tokio::io::AsyncRead + Unpin,
    W: tokio::io::AsyncWrite + Unpin,
{
    run_bridge_stream_inner(
        read_half,
        write_half,
        legacy_socket,
        BridgeMode::LiveHandoff,
    )
    .await
}

#[cfg(all(test, unix))]
mod runtime_command_compat_tests;

#[cfg(all(test, unix))]
mod public_acceptance_tests;

#[cfg(test)]
#[path = "framing_tests.rs"]
mod framing_tests;

#[cfg(all(test, unix))]
mod single_instance_tests {
    /// Two bridges must never both own the API socket.
    ///
    /// They used to: `run_bridge` unlinked whatever socket file was there and
    /// bound its own, so every on-demand spawn silently evicted the live
    /// bridge and its clients reported "harness API stream closed".
    #[test]
    fn a_second_bridge_cannot_take_the_socket() {
        let dir = std::env::temp_dir().join(format!("jcode-bridge-lock-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let socket = dir.join("jcode-api.sock");

        let first = super::single_instance_lock(&socket).unwrap();
        assert!(first.is_some(), "the first bridge must take the lock");
        assert!(
            super::single_instance_lock(&socket).unwrap().is_none(),
            "a second bridge must be refused while the first is alive"
        );

        // Once the owner is gone the lock is available again, so a crashed
        // bridge never wedges its replacement out.
        drop(first);
        assert!(super::single_instance_lock(&socket).unwrap().is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(all(test, unix))]
mod socket_permission_tests {
    /// The API socket must never be more permissive than the daemon socket it
    /// fronts.
    ///
    /// This regressed once: `UnixListener::bind` applies the process umask, so
    /// the socket landed at 0755 while the daemon socket it bridges to is
    /// 0600. Every guarantee behind the daemon socket was then reachable by
    /// any local user, including reading transcripts and spending the owner's
    /// provider tokens.
    #[tokio::test]
    async fn the_api_socket_is_owner_only() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!("jcode-api-perm-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let api_socket = dir.join("api.sock");
        let legacy_socket = dir.join("daemon.sock");

        let bridge_socket = api_socket.clone();
        let handle = tokio::spawn(async move {
            let _ = super::run_bridge(bridge_socket, legacy_socket).await;
        });

        // Wait for the bind, which happens before the accept loop.
        let mut mode = None;
        for _ in 0..100 {
            if let Ok(meta) = std::fs::metadata(&api_socket) {
                mode = Some(meta.permissions().mode() & 0o777);
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        handle.abort();
        let _ = std::fs::remove_dir_all(&dir);

        assert_eq!(
            mode,
            Some(0o600),
            "API socket must be owner-only (0600); a wider mode exposes every \
             session behind the bridge to other local users"
        );
    }
}

#[cfg(all(test, unix))]
mod fragmented_reply_tests;

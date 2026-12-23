// Purpose: Handle listener probes, stale socket cleanup, daemon locks and child startup notification.
// Invariants: Recheck liveness under the socket-specific lock before unlinking and preserve the ready descriptor handoff.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/socket.rs
// ├── crates/jcode-app-core/src/server/socket_endpoint.rs
// ├── crates/jcode-app-core/src/server/socket_readiness.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/transport/mod.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-sys/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: libc [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/socket.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/daemon.rs
// ├── crates/jcode-app-core/src/server/initialization.rs
// ├── crates/jcode-app-core/src/server/lifecycle.rs
// ├── crates/jcode-app-core/src/server/lifecycle/tests.rs
// ├── crates/jcode-app-core/src/server/reload.rs
// ├── crates/jcode-app-core/src/server/reload_handoff.rs
// ├── crates/jcode-app-core/src/server/runtime_upgrade.rs
// ├── crates/jcode-app-core/src/server/socket_tests.rs
// ├── crates/jcode-app-core/src/server/startup_tests.rs
// ├── crates/jcode-app-core/src/server_spawn.rs
// ├── crates/jcode-app-core/src/tool/communicate/transport.rs
// ├── crates/jcode-app-core/src/tool/debug_socket.rs
// ├── crates/jcode-tui/src/tui/app/helpers/launch.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_panel.rs
// └── crates/jcode-tui/src/tui/app/tui_state_session.rs
#[cfg(not(windows))]
use crate::transport::Stream;
use anyhow::Result;
use std::path::PathBuf;
#[cfg(any(unix, test))]
use std::time::{Duration, Instant};

#[path = "socket_endpoint.rs"]
mod endpoint;
use endpoint::resolved_socket_identity;
pub use endpoint::{
    connect_socket, debug_socket_path, default_socket_path, is_shared_socket, socket_path,
    socket_path_is_custom,
};
/// Callers own the main socket. A custom main name can itself end in -debug.sock.
pub fn cleanup_socket_pair(path: &std::path::Path) {
    let _ = std::fs::remove_file(path);
    let _ = std::fs::remove_file(crate::transport::debug_socket_path(path));
}

pub(super) async fn socket_has_live_listener(path: &std::path::Path) -> bool {
    #[cfg(windows)]
    {
        // `is_socket_path` performs one non-blocking named-pipe open and treats
        // ERROR_PIPE_BUSY as live. Do not follow it with a second connect: the
        // first probe can temporarily occupy the only published pipe instance
        // before the accept loop replaces it, making that second connect wait
        // forever inside the Windows ERROR_PIPE_BUSY retry loop.
        crate::transport::is_socket_path(path)
    }

    #[cfg(not(windows))]
    {
        crate::transport::is_socket_path(path) && Stream::connect(path).await.is_ok()
    }
}

/// Reap a provably-stale socket left behind by a dead daemon.
///
/// Background: after an upgrade or crash, the runtime socket file can survive
/// even though the daemon that owned it is gone. A client that finds the socket
/// path present but cannot connect/handshake gets wedged into a connect-retry
/// loop and never recovers on its own (see issues #277 and #291).
///
/// Safety: a live daemon holds an exclusive `flock` on this socket's daemon
/// lock ([`daemon_lock_path_for`]) for its entire lifetime. So if (a) the socket
/// has no live listener AND (b) we can acquire that exclusive lock, then no
/// daemon is running and the socket is provably stale. Only then do we unlink
/// the socket pair (main + debug) and the lock file. This can never strand a
/// live daemon, because a live daemon would either still be answering on the
/// socket or still be holding the lock.
///
/// Returns true if a stale socket was reaped.
#[cfg(unix)]
pub async fn reap_stale_socket_if_dead(path: &std::path::Path) -> bool {
    // Nothing to reap if the path isn't even present.
    if !crate::transport::is_socket_path(path) {
        return false;
    }

    // If a listener answers, the daemon is alive; never touch it.
    if socket_has_live_listener(path).await {
        return false;
    }

    // Try to grab this socket's daemon lock. If a live daemon holds it, this
    // fails and we leave everything alone (the daemon may just be slow to
    // answer).
    let lock_path = daemon_lock_path_for(path);
    let Ok(Some(_lock)) = try_acquire_daemon_lock(&lock_path) else {
        return false;
    };

    // Re-check the listener now that we hold the lock, to close the race where a
    // daemon bound the socket between our probe and acquiring the lock. (A real
    // daemon could not have given us the lock, but a brand-new daemon spawned in
    // the gap might be mid-startup before it acquired the lock itself.)
    if socket_has_live_listener(path).await {
        return false;
    }

    crate::logging::warn(&format!(
        "Reaping stale jcode socket with no live listener at {}",
        path.display()
    ));
    cleanup_socket_pair(path);
    // `_lock` (a DaemonLockGuard) removes the lock file when it drops at the end
    // of this scope, so the leftover lock is cleaned up too.
    true
}

#[cfg(not(unix))]
pub async fn reap_stale_socket_if_dead(_path: &std::path::Path) -> bool {
    // Windows named pipes do not leave filesystem socket nodes behind after a
    // process exits, so there is no stale artifact to reap. Probing and then
    // "cleaning" the pipe only consumes a live server instance temporarily.
    false
}

/// Return true if a live server process is listening on the socket path.
///
/// This is intentionally weaker than [`is_server_ready`]: a live listener may
/// still be finishing startup or be temporarily too busy to answer a ping
/// within the short readiness timeout. Callers that must avoid spawning a
/// duplicate daemon should prefer this check over a ping-only probe.
pub async fn has_live_listener(path: &std::path::Path) -> bool {
    socket_has_live_listener(path).await
}

/// Lock path that enforces "one daemon per socket".
///
/// The shared socket keeps the historical runtime-dir-scoped name, so a daemon
/// from an older build that only knows that name is still respected across an
/// upgrade. A custom `--socket` path gets its own sibling lock, so an isolated
/// server can bind it while the shared daemon keeps running: a runtime-wide
/// lock made the second server impossible, which is why `run --socket X` could
/// never get a listener on `X` (issue #1748). The spawn lock
/// (`cli::dispatch::spawn_lock_path`) has always been socket-scoped; this
/// aligns the daemon lock with it.
#[cfg(unix)]
pub(super) fn daemon_lock_path_for(socket: &std::path::Path) -> PathBuf {
    if is_shared_socket(socket) {
        return crate::storage::runtime_dir().join("jcode-daemon.lock");
    }

    // Derive the lock from the resolved identity, not the spelling: two
    // spellings of one custom socket must contend for the same lock, or two
    // daemons could bind the same socket.
    let resolved = resolved_socket_identity(socket);
    let filename = resolved
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("jcode.sock");
    resolved.with_file_name(format!("{filename}.daemon.lock"))
}

/// The daemon lock this process actually acquired.
///
/// Recorded at acquisition rather than recomputed at exit: the lock path is
/// derived from the socket, and the filesystem under that socket can change
/// while the server runs. Recomputing could name a different file and leave
/// the real lock behind (review of #1768, finding 2).
#[cfg(unix)]
static HELD_DAEMON_LOCK: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// Remove the daemon lock this process holds, on a path that exits without
/// unwinding and so skips [`DaemonLockGuard`]'s `Drop`.
///
/// Only the holder may do this: unlinking a lock another process holds would
/// let a third process lock a fresh inode and start a second daemon. `flock`
/// is released by process exit either way, so a file left behind is litter
/// rather than a stuck lock: but a per-run socket would leave one per run.
#[cfg(unix)]
pub(super) fn cleanup_held_daemon_lock() {
    if let Some(path) = HELD_DAEMON_LOCK.get() {
        let _ = std::fs::remove_file(path);
    }
}

#[cfg(unix)]
pub(super) struct DaemonLockGuard {
    _file: std::fs::File,
    path: PathBuf,
}

#[cfg(unix)]
impl Drop for DaemonLockGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

#[cfg(unix)]
pub(super) fn try_acquire_daemon_lock(path: &std::path::Path) -> Result<Option<DaemonLockGuard>> {
    use std::fs::OpenOptions;

    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }

    let file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(path)?;
    if jcode_sys::flock(&file, libc::LOCK_EX | libc::LOCK_NB).is_ok() {
        Ok(Some(DaemonLockGuard {
            _file: file,
            path: path.to_path_buf(),
        }))
    } else {
        Ok(None)
    }
}

/// True when another process holds this socket's daemon lock.
///
/// The holder owns the socket even while nothing can connect to it: it may be
/// between taking the lock and binding, or wedged with a full accept backlog.
/// A server spawned then can only fail on the lock, after provider startup.
/// This says nothing about readiness, and never creates or unlinks the lock.
#[cfg(unix)]
pub fn daemon_lock_is_held(socket: &std::path::Path) -> bool {
    use std::os::unix::fs::OpenOptionsExt;

    // O_NONBLOCK: a FIFO planted at the lock path must not hang the caller.
    let Ok(file) = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(daemon_lock_path_for(socket))
    else {
        return false;
    };
    // shortcut: flock has no query, so a free lock is held shared until `file`
    // drops, and a daemon taking the lock in that instant exits as a duplicate
    // (the spawn after a free result races it the same way). Record the
    // holder's pid in the lock file if a contention-free probe is ever needed.
    matches!(
        jcode_sys::flock(&file, libc::LOCK_SH | libc::LOCK_NB),
        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock
    )
}

#[cfg(unix)]
pub(super) fn acquire_daemon_lock_for(socket: &std::path::Path) -> Result<DaemonLockGuard> {
    let path = daemon_lock_path_for(socket);
    let guard = try_acquire_daemon_lock(&path)?.ok_or_else(|| {
        anyhow::anyhow!(
            "Another jcode server process is already running on socket {}",
            socket.display()
        )
    })?;
    let _ = HELD_DAEMON_LOCK.set(path);
    Ok(guard)
}

#[cfg(unix)]
pub(super) fn mark_close_on_exec<T: std::os::fd::AsFd>(io: &T) -> std::io::Result<()> {
    jcode_sys::set_cloexec(io, true)
}

/// Leave a socket file with no listener behind it, as a crashed daemon does.
/// Tests must not get this by dropping a listener: a process another thread
/// spawns can inherit the listening fd before close-on-exec is set (macOS has
/// no atomic SOCK_CLOEXEC) and keep accepting. A bound socket that never
/// listened refuses connections even when inherited.
#[cfg(all(test, unix))]
pub(crate) fn bind_stale_socket(path: &std::path::Path) {
    use std::os::unix::ffi::OsStrExt;
    let bytes = path.as_os_str().as_bytes();
    // SAFETY: sockaddr_un is plain C data for which all-zero bytes are valid.
    let mut addr: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
    assert!(bytes.len() < addr.sun_path.len(), "socket path too long");
    for (dst, src) in addr.sun_path.iter_mut().zip(bytes) {
        *dst = *src as libc::c_char;
    }
    // SAFETY: socket takes no pointers.
    let fd = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0) };
    assert!(fd >= 0, "socket: {}", std::io::Error::last_os_error());
    // SAFETY: fd is open, and the pointer and length describe the live addr.
    let rc = unsafe {
        libc::bind(
            fd,
            (&addr as *const libc::sockaddr_un).cast(),
            std::mem::size_of::<libc::sockaddr_un>() as libc::socklen_t,
        )
    };
    let err = std::io::Error::last_os_error();
    // SAFETY: fd is open and owned here; nothing uses it after this close.
    unsafe { libc::close(fd) };
    assert_eq!(rc, 0, "bind stale socket: {err}");
}

pub fn set_socket_path(path: &str) {
    crate::env::set_var("JCODE_SOCKET", path);
}

/// The server this process started last, kept while it has not come up.
///
/// A start that fails or is cancelled leaves its child running: it may be a
/// slow but healthy daemon, so it is never killed. Without this record every
/// retry added one more child stuck in startup.
// shortcut: one slot, so a start for another socket drops the older record.
// Key it by socket if one process ever retries two sockets in turn.
#[cfg(unix)]
static UNFINISHED_START: std::sync::Mutex<Option<(PathBuf, std::process::Child)>> =
    std::sync::Mutex::new(None);

/// Records its child in [`UNFINISHED_START`] when dropped before the server is
/// ready, which covers a failed wait and a cancelled future alike.
#[cfg(unix)]
struct ServerStart {
    socket: PathBuf,
    child: Option<std::process::Child>,
}

#[cfg(unix)]
impl Drop for ServerStart {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            drain_server_stderr(&mut child);
            // Once per spawned child: retries wait on it and callers such as
            // the keepalive drop their error, so this is the only trace.
            if matches!(child.try_wait(), Ok(None)) {
                crate::logging::warn(&format!(
                    "jcode server pid {} has not finished starting on {}. Further starts for this socket wait for it until it answers or exits.",
                    child.id(),
                    self.socket.display()
                ));
            }
            *UNFINISHED_START
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) =
                Some((std::mem::take(&mut self.socket), child));
        }
    }
}

/// Pid of the unfinished start for `socket`, if it is still running. An exited
/// one is reaped and forgotten.
#[cfg(unix)]
fn unfinished_start_pid(socket: &std::path::Path) -> Option<u32> {
    let mut slot = UNFINISHED_START
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (path, child) = slot.as_mut()?;
    if path != socket {
        return None;
    }
    if matches!(child.try_wait(), Ok(None)) {
        return Some(child.id());
    }
    *slot = None;
    None
}

#[cfg(unix)]
fn drain_server_stderr(child: &mut std::process::Child) {
    if let Some(mut stderr) = child.stderr.take() {
        // The shared daemon outlives the spawning client. Keep draining the
        // stderr pipe after startup so later reloads cannot die on SIGPIPE
        // when they emit provider/model selection notices during boot.
        std::thread::spawn(move || {
            let mut sink = std::io::sink();
            let _ = std::io::copy(&mut stderr, &mut sink);
        });
    }
}

/// Spawn a server child process and wait until it signals readiness.
///
/// Creates an anonymous pipe, passes the write-end fd to the child via
/// `JCODE_READY_FD`, and awaits a single byte on the read end. The server
/// calls `signal_ready_fd()` once its accept loops are spawned, so the future
/// resolves only after the daemon can start servicing client requests.
///
/// Falls back to a short poll loop if the pipe read times out (e.g. server
/// built without ready-fd support, or crash before bind).
///
/// While a server this process started earlier for the same socket is still
/// starting, waits for that one and spawns nothing.
#[cfg(unix)]
pub async fn spawn_server_notify(cmd: &mut std::process::Command) -> Result<()> {
    use std::os::fd::AsRawFd;
    use std::os::unix::process::CommandExt;

    let socket = socket_path();
    if let Some(pid) = unfinished_start_pid(&socket) {
        if wait_for_server_ready(&socket, Duration::from_secs(5))
            .await
            .is_ok()
        {
            return Ok(());
        }
        anyhow::bail!(
            "The jcode server started earlier (pid {pid}) has not finished starting on {}. Not starting another.",
            socket.display()
        );
    }

    // Create a pipe: fds[0] = read end, fds[1] = write end.
    // Use pipe2 with O_CLOEXEC on the read end (parent keeps it).
    // The write end needs CLOEXEC cleared so it survives exec in the child.
    let (read_end, write_end) =
        jcode_sys::pipe().map_err(|err| anyhow::anyhow!("pipe() failed: {err}"))?;
    let write_fd = write_end.as_raw_fd();

    // Set CLOEXEC on the read end (parent only)
    jcode_sys::set_cloexec(&read_end, true)?;

    // Pass the write-end fd to the child and tell it the fd number.
    // SAFETY: the hook only makes async-signal-safe fcntl and setsid calls on
    // a descriptor that the parent keeps open until spawn returns.
    unsafe {
        cmd.pre_exec(move || {
            // Clear CLOEXEC on the write end so it survives exec
            jcode_sys::set_cloexec_raw(write_fd, false)?;
            jcode_sys::setsid()
        });
    }
    cmd.env("JCODE_READY_FD", write_fd.to_string());

    let mut start = ServerStart {
        socket,
        child: Some(cmd.spawn()?),
    };

    // Close our copy of the write end so we get EOF if the child dies.
    drop(write_end);

    // Wait for the ready signal (or timeout / child death).
    let read_file = std::fs::File::from(read_end);
    let mut async_file = tokio::fs::File::from_std(read_file);
    let mut buf = [0u8; 1];
    match tokio::time::timeout(
        Duration::from_secs(10),
        tokio::io::AsyncReadExt::read(&mut async_file, &mut buf),
    )
    .await
    {
        Ok(Ok(1)) => {
            crate::logging::info("Server signalled ready via pipe");
        }
        Ok(Ok(_)) => {
            if let Some(child) = start.child.as_mut()
                && let Some(status) = child.try_wait()?
            {
                handle_server_start_exit(child, status).await?;
            }
            crate::logging::info(
                "Server closed ready pipe without signalling; falling back to poll",
            );
            wait_for_server_ready(&socket_path(), Duration::from_secs(5)).await?;
        }
        Ok(Err(e)) => {
            crate::logging::info(&format!(
                "Ready pipe read error: {}; falling back to poll",
                e
            ));
            wait_for_server_ready(&socket_path(), Duration::from_secs(5)).await?;
        }
        Err(_) => {
            crate::logging::info("Timed out waiting for server ready signal; falling back to poll");
            wait_for_server_ready(&socket_path(), Duration::from_secs(5)).await?;
        }
    }

    if let Some(mut child) = start.child.take() {
        drain_server_stderr(&mut child);
    }

    Ok(())
}

#[path = "socket_readiness.rs"]
mod readiness;
pub use readiness::{is_server_ready, wait_for_server_ready};

#[cfg(unix)]
pub(super) fn take_server_start_stderr(child: &mut std::process::Child) -> String {
    use std::io::Read;

    child
        .stderr
        .take()
        .and_then(|mut stderr| {
            let mut buf = String::new();
            stderr.read_to_string(&mut buf).ok()?;
            Some(buf)
        })
        .unwrap_or_default()
}

#[cfg(unix)]
pub(super) fn server_start_matches_existing_server(stderr_output: &str) -> bool {
    stderr_output.contains("Another jcode server process is already running")
        || stderr_output.contains("Refusing to replace active server socket")
}

#[cfg(any(unix, test))]
pub(super) async fn wait_for_existing_server(path: &std::path::Path, timeout: Duration) -> bool {
    let start = Instant::now();
    while start.elapsed() < timeout {
        if is_server_ready(path).await || has_live_listener(path).await {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    false
}

#[cfg(unix)]
pub(super) fn format_server_start_error(
    status: std::process::ExitStatus,
    stderr_output: &str,
) -> String {
    if stderr_output.trim().is_empty() {
        format!(
            "Server exited before signalling ready ({}). Check logs at ~/.jcode/logs/",
            status
        )
    } else {
        format!(
            "Server exited before signalling ready ({}):\n{}",
            status,
            stderr_output.trim()
        )
    }
}

#[cfg(unix)]
pub(super) async fn handle_server_start_exit(
    child: &mut std::process::Child,
    status: std::process::ExitStatus,
) -> Result<()> {
    let stderr_output = take_server_start_stderr(child);
    if server_start_matches_existing_server(&stderr_output) {
        let socket_path = socket_path();
        if wait_for_existing_server(&socket_path, Duration::from_secs(5)).await {
            crate::logging::info(
                "Server spawn raced with an existing daemon; treating startup as successful",
            );
            return Ok(());
        }
    }

    anyhow::bail!(format_server_start_error(status, &stderr_output));
}

/// Write a single byte to the fd in `JCODE_READY_FD` and close it.
/// Called after startup plumbing is ready so the parent process knows the
/// server can accept and service client requests. The env var is cleared so child
/// processes (e.g. tool subprocesses) don't inherit a stale fd.
pub(super) fn signal_ready_fd() {
    #[cfg(unix)]
    {
        use std::os::unix::io::FromRawFd;

        if let Ok(fd_str) = jcode_env::var("JCODE_READY_FD") {
            crate::env::remove_var("JCODE_READY_FD");
            if let Ok(fd) = fd_str.parse::<i32>() {
                // SAFETY: JCODE_READY_FD names a pipe write end that the spawning parent
                // handed only to this process. The variable is removed above, so this is
                // the only place that takes ownership and closes it.
                let mut file = unsafe { std::fs::File::from_raw_fd(fd) };
                let _ = std::io::Write::write_all(&mut file, b"R");
                // file is dropped here which closes the fd
            }
        }
    }
}

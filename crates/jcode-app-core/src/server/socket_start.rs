// Purpose: Spawn a server child, wait for its ready signal and remember a start that has not finished.
// Invariants: Never kill an unfinished child and never start a second one for the same socket while it runs.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/socket_start.rs
// ├── crates/jcode-app-core/src/server/socket.rs
// ├── crates/jcode-app-core/src/server/socket_endpoint.rs
// ├── crates/jcode-app-core/src/server/socket_readiness.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-sys/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/socket_start.rs
// ├── crates/jcode-app-core/src/server/socket.rs
// └── crates/jcode-app-core/src/server/socket_handoff_tests.rs
use super::{handle_server_start_exit, socket_path, wait_for_server_ready};
use anyhow::Result;
use std::path::PathBuf;
use std::time::Duration;

/// The server this process started last, kept while it has not come up.
///
/// A start that fails or is cancelled leaves its child running: it may be a
/// slow but healthy daemon, so it is never killed. Without this record every
/// retry added one more child stuck in startup.
// shortcut: one slot, so a start for another socket drops the older record.
// Key it by socket if one process ever retries two sockets in turn.
static UNFINISHED_START: std::sync::Mutex<Option<(PathBuf, std::process::Child)>> =
    std::sync::Mutex::new(None);

/// Records its child in [`UNFINISHED_START`] when dropped before the server is
/// ready, which covers a failed wait and a cancelled future alike.
struct ServerStart {
    socket: PathBuf,
    child: Option<std::process::Child>,
}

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

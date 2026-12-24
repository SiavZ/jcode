// Purpose: Start and close the owned SSH connection behind a local TUI socket.
// Invariants: The socket folder is private. Closing the transport never stops the remote daemon.
// Outbound module/file tree:
// src/cli/ssh_transport.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// ├── external: tempfile [runtime]
// ├── external: tokio [runtime]
// ├── src/cli/ssh_transport/accept.rs
// ├── src/cli/ssh_transport/backoff.rs
// ├── src/cli/ssh_transport/connection.rs
// ├── src/cli/ssh_transport/handshake.rs
// ├── src/cli/ssh_transport/options.rs
// ├── src/cli/ssh_transport/owned_child.rs
// ├── src/cli/ssh_transport/stdio_bridge.rs
// ├── src/cli/ssh_transport/tests.rs
// └── src/cli/ssh_transport/timing.rs
//! Native TUI transport over owned, non-interactive OpenSSH connections.
//!
//! The private local socket is only an adapter. Each connection carries the
//! native Request/ServerEvent protocol, not the SDK harness API. Closing it
//! closes SSH and its bridge, never the remote shared daemon.

use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::net::UnixListener;
use tokio::sync::watch;
use tokio::task::JoinHandle;

mod accept;
mod backoff;
mod connection;
mod handshake;
mod options;
mod owned_child;
mod stdio_bridge;
#[cfg(test)]
mod tests;
mod timing;

use accept::accept_connections;
use connection::SshConnection;
pub(crate) use handshake::NativeHandshake;
use options::SshOptions;
pub(crate) use stdio_bridge::run_stdio;

const STDERR_LIMIT: usize = 16 * 1024;
const STARTUP_TIMEOUT: Duration = Duration::from_secs(30);
const CLOUD_WAKE_TIMEOUT: Duration = Duration::from_secs(150);
const MAX_CONNECTIONS: usize = 32;
const RECONNECT_BACKOFF_MAX: Duration = Duration::from_secs(30);

fn private_directory() -> Result<tempfile::TempDir> {
    use std::os::unix::fs::PermissionsExt;
    let permissions = std::fs::Permissions::from_mode(0o700);
    // tempfile's directory default is 0777 subject to umask, unlike its file
    // default. Set the creation mode, so there is no permissive chmod window.
    let directory = tempfile::Builder::new()
        .prefix("jcode-ssh-")
        .permissions(permissions.clone())
        .tempdir()?;
    // Restore owner access even under an unusually restrictive owner umask.
    std::fs::set_permissions(directory.path(), permissions)?;
    Ok(directory)
}

/// Lifetime guard for the private socket and all its SSH children.
pub(crate) struct NativeSsh {
    _directory: tempfile::TempDir,
    socket: PathBuf,
    host: String,
    handshake: NativeHandshake,
    stop: watch::Sender<bool>,
    manager: Option<JoinHandle<()>>,
}

impl NativeSsh {
    pub async fn connect_with_workspace(
        host: &str,
        remote_binary: &str,
        daemon_socket: Option<&str>,
        remote_working_dir: Option<&str>,
    ) -> Result<Self> {
        let mut options = SshOptions::new(host, remote_binary)?;
        if daemon_socket
            .is_some_and(|socket| socket.is_empty() || socket.chars().any(char::is_control))
        {
            bail!(
                "remote daemon socket must be a literal nonempty path without control characters"
            );
        }
        options.daemon_socket = daemon_socket.map(str::to_owned);
        if remote_working_dir
            .is_some_and(|path| path.is_empty() || path.chars().any(char::is_control))
        {
            bail!(
                "remote working directory must be a literal nonempty path without control characters"
            );
        }
        options.working_dir = remote_working_dir.map(str::to_owned);
        let probe = SshConnection::connect(&options).await?;
        let handshake = probe.handshake.clone();
        // Keep reconnects on the workspace already resolved and verified by remote --cwd.
        options.working_dir = Some(handshake.working_dir.clone());

        let directory = private_directory()?;
        let socket = directory.path().join("native.sock");
        let listener = UnixListener::bind(&socket)?;
        let (stop, stopped) = watch::channel(false);
        let manager = tokio::spawn(accept_connections(listener, options, stopped, Some(probe)));
        Ok(Self {
            _directory: directory,
            socket,
            host: host.into(),
            handshake,
            stop,
            manager: Some(manager),
        })
    }

    pub fn socket_path(&self) -> &Path {
        &self.socket
    }
    pub fn host(&self) -> &str {
        &self.host
    }
    pub fn handshake(&self) -> &NativeHandshake {
        &self.handshake
    }
    pub fn remote_working_dir(&self) -> &str {
        &self.handshake.working_dir
    }

    /// Close and reap owned SSH children before the Tokio runtime shuts down.
    /// Keep the guard outside a signal/TUI select and await this on either exit.
    pub async fn close(&mut self) -> Result<()> {
        let _ = self.stop.send(true);
        let _ = std::fs::remove_file(&self.socket);
        let Some(mut manager) = self.manager.take() else {
            return Ok(());
        };
        match tokio::time::timeout(Duration::from_secs(5), &mut manager).await {
            Ok(result) => result.context("native SSH cleanup task failed"),
            Err(_) => {
                // Dropping the manager's JoinSet drops every owned-child guard.
                manager.abort();
                let _ = manager.await;
                bail!("native SSH cleanup timed out; owned child tasks were aborted")
            }
        }
    }
}

impl Drop for NativeSsh {
    fn drop(&mut self) {
        let _ = self.stop.send(true);
        // Remove the address immediately so nobody can dial after guard drop.
        let _ = std::fs::remove_file(&self.socket);
    }
}

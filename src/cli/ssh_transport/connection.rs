// Purpose: Start one SSH process, read its handshake and relay a client stream.
// Invariants: The child is reaped on shutdown and killed on drop. Kept stderr has a size limit.
// Outbound module/file tree:
// src/cli/ssh_transport/connection.rs
// ├── crates/jcode-sys/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: libc [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// ├── src/cli/cloud_ephemeral.rs
// ├── src/cli/cloud_managed.rs
// ├── src/cli/cloud_mux.rs
// ├── src/cli/ssh_transport.rs
// ├── src/cli/ssh_transport/handshake.rs
// ├── src/cli/ssh_transport/options.rs
// ├── src/cli/ssh_transport/owned_child.rs
// └── src/cli/ssh_transport/timing.rs
use anyhow::{Context, Result};
use std::os::unix::process::CommandExt;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, BufReader};
use tokio::process::{ChildStdin, ChildStdout, Command};
use tokio::task::JoinHandle;

use super::handshake::{NativeHandshake, read_handshake};
use super::options::SshOptions;
use super::owned_child::OwnedChild;
use super::timing::StartupTiming;
use super::{CLOUD_WAKE_TIMEOUT, STARTUP_TIMEOUT, STDERR_LIMIT};

pub(super) struct SshConnection {
    pub(super) child: OwnedChild,
    pub(super) reader: BufReader<ChildStdout>,
    pub(super) writer: ChildStdin,
    stderr: Arc<Mutex<Vec<u8>>>,
    stderr_task: JoinHandle<()>,
    pub(super) handshake: NativeHandshake,
}

impl SshConnection {
    pub(super) async fn connect(options: &SshOptions) -> Result<Self> {
        // Waking cloud hosts and starting their daemon exceeds the plain SSH deadline.
        let cloud = super::super::cloud_managed::is_managed(&options.host)
            || super::super::cloud_ephemeral::host_id(&options.host).is_some();
        let (deadline, attempts) = if cloud {
            (CLOUD_WAKE_TIMEOUT, 2)
        } else {
            (STARTUP_TIMEOUT, 1)
        };
        let mut last = anyhow::anyhow!("no SSH connection attempt was made");
        for _ in 0..attempts {
            // Sessions on the shared master skip authorization and key exchange.
            super::super::cloud_mux::ensure(&options.host, deadline).await;
            match Self::spawn(options.command()?, deadline).await {
                Ok(connection) => return Ok(connection),
                Err(error) => last = error,
            }
        }
        Err(last.context(format!("connecting native Jcode on {}", options.host)))
    }

    pub(super) async fn spawn(command: Command, deadline: Duration) -> Result<Self> {
        let mut timing = StartupTiming::new();
        let mut connection = Self::spawn_process(command)?;
        if let Err(error) = connection
            .establish(tokio::time::Instant::now() + deadline)
            .await
        {
            connection.shutdown().await;
            return Err(error.context(connection.diagnostic()));
        }
        timing.success();
        Ok(connection)
    }

    pub(super) fn spawn_process(mut command: Command) -> Result<Self> {
        command.as_std_mut().process_group(0);
        #[cfg(target_os = "linux")]
        {
            let parent_pid = std::process::id();
            // SIGKILL/process::exit skip guards, so bind SSH lifetime to this UI.
            // SAFETY: the hook only calls async-signal-safe jcode_sys wrappers.
            unsafe {
                command.as_std_mut().pre_exec(move || {
                    jcode_sys::set_parent_death_signal(libc::SIGKILL)?;
                    if jcode_sys::getppid() as u32 != parent_pid {
                        jcode_sys::raise(libc::SIGKILL);
                    }
                    Ok(())
                });
            }
        }
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut child = OwnedChild(command.spawn().context("starting system ssh")?);
        let reader = BufReader::new(child.0.stdout.take().context("SSH stdout missing")?);
        let writer = child.0.stdin.take().context("SSH stdin missing")?;
        let mut stderr_pipe = child.0.stderr.take().context("SSH stderr missing")?;
        let stderr = Arc::new(Mutex::new(Vec::new()));
        let buffer = Arc::clone(&stderr);
        let stderr_task = tokio::spawn(async move {
            let mut chunk = [0u8; 4096];
            while let Ok(n) = stderr_pipe.read(&mut chunk).await {
                if n == 0 {
                    break;
                }
                if let Ok(mut bytes) = buffer.lock() {
                    bytes.extend_from_slice(&chunk[..n]);
                    if bytes.len() > STDERR_LIMIT {
                        let excess = bytes.len() - STDERR_LIMIT;
                        bytes.drain(..excess);
                    }
                }
            }
        });
        Ok(Self {
            child,
            reader,
            writer,
            stderr,
            stderr_task,
            handshake: NativeHandshake {
                kind: String::new(),
                protocol: 0,
                version: String::new(),
                working_dir: String::new(),
                socket_path: String::new(),
            },
        })
    }

    pub(super) async fn establish(&mut self, deadline: tokio::time::Instant) -> Result<()> {
        self.handshake = tokio::time::timeout_at(deadline, read_handshake(&mut self.reader))
            .await
            .context("SSH startup/handshake timed out")??;
        Ok(())
    }

    pub(super) fn diagnostic(&self) -> String {
        let stderr = self
            .stderr
            .lock()
            .map(|bytes| String::from_utf8_lossy(&bytes).trim().to_owned())
            .unwrap_or_default();
        format!(
            "Native SSH connection closed. Verify SSH credentials/known_hosts and remote `jcode server stdio` support. {stderr}"
        )
    }

    pub(super) async fn shutdown(&mut self) {
        self.child.kill();
        let _ = tokio::time::timeout(Duration::from_secs(2), self.child.0.wait()).await;
        if tokio::time::timeout(Duration::from_millis(100), &mut self.stderr_task)
            .await
            .is_err()
        {
            self.stderr_task.abort();
        }
    }
}

impl Drop for SshConnection {
    fn drop(&mut self) {
        self.stderr_task.abort();
    }
}

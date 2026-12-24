// Purpose: Send a private payload to a command and read its reply before a deadline.
// Invariants: The child is killed when the exchange fails or passes its deadline. The reply has a size limit.
// Outbound module/file tree:
// src/cli/cloud_env/private_transport.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-sys/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: libc [runtime]
// └── external: std [runtime]
use anyhow::{Result, bail};
use std::process::Command;
#[cfg(unix)]
use {
    anyhow::Context,
    std::io::{Read, Write},
    std::process::Stdio,
};

pub(super) fn exchange_bounded(
    mut command: Command,
    bytes: Vec<u8>,
    timeout: std::time::Duration,
) -> Result<Vec<u8>> {
    #[cfg(not(unix))]
    {
        // Release the unused command and private input on unsupported platforms.
        drop((command, bytes, timeout));
        bail!("private transport unsupported");
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let own_process_group = jcode_env::var_os("JCODE_CLOUD_ENV_SESSION").is_none();
        // Keep fulfillment inside the TUI-owned disconnect cancellation group.
        if own_process_group {
            command.process_group(0);
        }
        let mut child = command
            .spawn()
            .map_err(|_| anyhow::anyhow!("environment transport unavailable"))?;
        let result = (|| -> Result<Vec<u8>> {
            let mut stdin = child.stdin.take();
            let mut stdout = child.stdout.take().context("stdout")?;
            let stdin_fd = {
                use std::os::fd::AsFd;
                stdin.as_ref().context("stdin")?.as_fd()
            };
            for fd in [stdin_fd, std::os::fd::AsFd::as_fd(&stdout)] {
                anyhow::ensure!(
                    jcode_sys::set_nonblocking(fd).is_ok(),
                    "cannot configure private pipe"
                );
            }
            let deadline = std::time::Instant::now() + timeout;
            let mut sent = 0;
            let mut response = Vec::new();
            let mut eof = false;
            let mut status = None;
            loop {
                anyhow::ensure!(
                    std::time::Instant::now() < deadline,
                    "environment transport timed out"
                );
                if let Some(input) = stdin.as_mut() {
                    if sent < bytes.len() {
                        match input.write(&bytes[sent..]) {
                            Ok(0) => bail!("private pipe closed"),
                            Ok(count) => sent += count,
                            Err(e)
                                if matches!(
                                    e.kind(),
                                    std::io::ErrorKind::WouldBlock
                                        | std::io::ErrorKind::Interrupted
                                ) => {}
                            Err(_) => bail!("private pipe write failed"),
                        }
                    }
                    if sent == bytes.len() {
                        stdin.take();
                    }
                }
                if !eof {
                    let mut buffer = [0; 1024];
                    match stdout.read(&mut buffer) {
                        Ok(0) => eof = true,
                        Ok(count) => {
                            response.extend_from_slice(&buffer[..count]);
                            anyhow::ensure!(response.len() <= 4096, "invalid status");
                        }
                        Err(e)
                            if matches!(
                                e.kind(),
                                std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted
                            ) => {}
                        Err(_) => bail!("private pipe read failed"),
                    }
                }
                if status.is_none() {
                    status = child.try_wait()?;
                }
                if let Some(status) = status {
                    anyhow::ensure!(status.success(), "transport failed");
                    if eof {
                        anyhow::ensure!(sent == bytes.len(), "incomplete transfer");
                        return Ok(response);
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        })();
        if result.is_err() {
            if own_process_group
                && let Err(error) = jcode_sys::kill_group(child.id() as i32, libc::SIGKILL)
                && error.raw_os_error() != Some(libc::ESRCH)
            {
                crate::logging::warn("private transport process group cleanup failed");
            }
            match child.kill() {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::InvalidInput => {}
                Err(_) => crate::logging::warn("private transport process cleanup failed"),
            }
        }
        child
            .wait()
            .map_err(|_| anyhow::anyhow!("private transport reaping failed"))?;
        result
    }
}

// Purpose: Tell a dropped SSH connection from a command failure and retry the first.
// Invariants: A remote command failure is never retried.
// Outbound module/file tree:
// src/cli/cloud_move/transport/retry.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── src/cli/cloud_move/transport.rs
use anyhow::{Context, Result};
use std::process::Command;

use super::step;

/// `ssh` exits 255 for connection-level failures (DNS, refused, reset, timeout
/// while the machine wakes). Those are safe to retry for idempotent calls.
pub(super) const SSH_CONNECTION_FAILURE: i32 = 255;
pub(super) const SSH_ATTEMPTS: u32 = 3;

pub(super) fn ssh_connection_failed(status: &std::process::ExitStatus) -> bool {
    status.code() == Some(SSH_CONNECTION_FAILURE)
}

/// Marks an SSH transport drop (exit 255) so idempotent steps can retry.
#[derive(Debug)]
pub(super) struct SshDropped(pub(super) String);

impl std::fmt::Display for SshDropped {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for SshDropped {}

/// Retry an idempotent remote step when only the SSH connection dropped.
pub(in crate::cli::cloud_move) fn retry_ssh<T>(
    host: &str,
    what: &str,
    mut op: impl FnMut() -> Result<T>,
) -> Result<T> {
    let mut attempt = 1;
    loop {
        match op() {
            Err(error)
                if error.downcast_ref::<SshDropped>().is_some() && attempt < SSH_ATTEMPTS =>
            {
                step(
                    "transfer",
                    &format!(
                        "connection to `{host}` dropped during {what}, retrying ({attempt}/{SSH_ATTEMPTS})"
                    ),
                );
                std::thread::sleep(std::time::Duration::from_secs(2 * attempt as u64));
                attempt += 1;
            }
            other => return other,
        }
    }
}

/// Preserve SSH diagnostics instead of reporting every failure as a drop.
pub(super) fn ssh_retry_message(host: &str, attempt: u32, stderr: &[u8]) -> String {
    let reason = String::from_utf8_lossy(stderr);
    let reason = reason.trim();
    let message = format!("connection to `{host}` failed, retrying ({attempt}/{SSH_ATTEMPTS})");
    if reason.is_empty() {
        message
    } else {
        format!("{message}: {reason}")
    }
}

/// Run an idempotent remote command, retrying connection-level SSH failures
/// with a short backoff. Remote command failures are returned immediately.
pub(super) fn output_with_ssh_retry(
    mut build: impl FnMut() -> Result<Command>,
    host: &str,
) -> Result<std::process::Output> {
    let mut attempt = 1;
    loop {
        let output = build()?
            .output()
            .with_context(|| format!("failed to reach cloud host `{host}`"))?;
        if output.status.success()
            || !ssh_connection_failed(&output.status)
            || attempt >= SSH_ATTEMPTS
        {
            return Ok(output);
        }
        step("prepare", &ssh_retry_message(host, attempt, &output.stderr));
        std::thread::sleep(std::time::Duration::from_secs(2 * attempt as u64));
        attempt += 1;
    }
}

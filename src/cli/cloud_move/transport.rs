// Purpose: Resolve the cloud host and run remote jcode commands over SSH.
// Invariants: Remote arguments are shell-quoted. The managed host uses its private SSH config.
// Outbound module/file tree:
// src/cli/cloud_move/transport.rs
// ├── crates/jcode-base/src/auth/transfer.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/subscription_catalog.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// ├── src/cli/cloud_managed.rs
// ├── src/cli/cloud_move.rs
// ├── src/cli/cloud_move/transport/bounded_output.rs
// ├── src/cli/cloud_move/transport/credentials.rs
// ├── src/cli/cloud_move/transport/development_binary.rs
// ├── src/cli/cloud_move/transport/preflight.rs
// ├── src/cli/cloud_move/transport/retry.rs
// └── src/cli/cloud_move/transport/tests.rs
//! SSH transport, host capability checks, and private credential channels.

mod bounded_output;
mod credentials;
mod development_binary;
mod preflight;
mod retry;
#[cfg(all(test, unix))]
mod tests;

use bounded_output::output_before;
pub(super) use retry::retry_ssh;
use retry::{SSH_ATTEMPTS, SshDropped, ssh_connection_failed, ssh_retry_message};

#[cfg(all(test, unix))]
use super::{CloudAccount, REQUIRED_REMOTE_COMMANDS};
use super::{shell_quote, step};
#[cfg(all(test, unix))]
use crate::auth::transfer;
use anyhow::{Context, Result, bail};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

#[derive(Debug, Clone, Default)]
pub(crate) struct Target {
    pub host: Option<String>,
    pub remote_binary: Option<String>,
    pub transport: Option<String>,
}

impl Target {
    pub(super) fn resolve_host(&self) -> Result<String> {
        if let Some(host) = self.host.clone().filter(|h| !h.trim().is_empty()) {
            return Ok(host);
        }
        if let Ok(host) = jcode_env::var("JCODE_CLOUD_HOST")
            && !host.trim().is_empty()
        {
            return Ok(host);
        }
        if super::super::cloud_managed::account_available() {
            return Ok(super::super::cloud_managed::HOST.to_string());
        }
        bail!(
            "{} To use your own machine instead, pass --host <ssh-alias> or set JCODE_CLOUD_HOST.",
            crate::subscription_catalog::cloud_account_required_message()
        )
    }

    pub(super) fn remote_binary(&self) -> String {
        self.remote_binary
            .clone()
            .or_else(|| match jcode_env::var("JCODE_CLOUD_REMOTE_BINARY") {
                Ok(binary) => Some(binary),
                Err(std::env::VarError::NotPresent) => None,
                Err(std::env::VarError::NotUnicode(_)) => {
                    crate::logging::info(
                        "cloud move: ignoring non-Unicode JCODE_CLOUD_REMOTE_BINARY",
                    );
                    None
                }
            })
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "jcode".to_string())
    }

    /// `ssh` with the options every cloud call uses, including the private
    /// config for the managed machine.
    pub(super) fn ssh_command(host: &str) -> Result<Command> {
        let mut command = jcode_env::command("ssh");
        if super::super::cloud_managed::is_managed(host) {
            command.args(super::super::cloud_managed::ssh_args()?);
        }
        command.args(["-T", "-o", "BatchMode=yes", "-o", "ConnectTimeout=30", "--"]);
        command.arg(host);
        Ok(command)
    }

    /// Run a raw shell script on the target (managed-machine preparation).
    fn run_shell(&self, host: &str, script: &str) -> Result<()> {
        let mut attempt = 1;
        loop {
            let mut command = Self::ssh_command(host)?;
            command.arg("bash -s");
            command
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::piped());
            let mut child = command.spawn()?;
            // SSH connection status controls retries, but successful execution
            // must also confirm the entire preparation script was written.
            let written = child
                .stdin
                .take()
                .context("ssh stdin")?
                .write_all(script.as_bytes());
            let output = child.wait_with_output()?;
            for line in String::from_utf8_lossy(&output.stderr).lines() {
                if line.starts_with("[cloud prepare timing] ")
                    || line.starts_with("[cloud prepare] capability cache warm=")
                {
                    crate::logging::info(line);
                }
            }
            if output.status.success() {
                written.context("send cloud preparation script")?;
                return Ok(());
            }
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            // The prepare script is idempotent and serialized by its own lock.
            if ssh_connection_failed(&output.status) && attempt < SSH_ATTEMPTS {
                step("prepare", &ssh_retry_message(host, attempt, &output.stderr));
                std::thread::sleep(std::time::Duration::from_secs(2 * attempt as u64));
                attempt += 1;
                continue;
            }
            if stderr.is_empty() {
                bail!("remote script failed ({})", output.status);
            }
            bail!("{stderr}");
        }
    }

    pub(super) fn remote_command(&self, host: &str, args: &[&str]) -> Result<Command> {
        let binary = shell_quote(&self.remote_binary());
        let quoted: Vec<String> = args.iter().map(|arg| shell_quote(arg)).collect();
        let remote_cmd = format!(
            "PATH=\"$HOME/.local/bin:$HOME/.cargo/bin:$PATH\"; export PATH; exec {binary} --no-update --no-selfdev {}",
            quoted.join(" ")
        );
        let command = match self.transport.as_deref() {
            Some(transport) => {
                let mut parts = transport.split_whitespace();
                let program = parts
                    .next()
                    .ok_or_else(|| anyhow::anyhow!("empty --transport"))?;
                let mut command = jcode_env::command(program);
                command.args(parts).arg(&remote_cmd);
                command
            }
            None => {
                let mut command = Self::ssh_command(host)?;
                command.arg(&remote_cmd);
                command
            }
        };
        Ok(command)
    }

    /// Run `jcode <args>` on the target, feeding `stdin` and returning stdout.
    pub(super) fn run_remote(
        &self,
        host: &str,
        args: &[&str],
        stdin: Option<&Path>,
    ) -> Result<Vec<u8>> {
        self.run_remote_until(host, args, stdin, None)
    }

    pub(super) fn run_remote_until(
        &self,
        host: &str,
        args: &[&str],
        stdin: Option<&Path>,
        deadline: Option<std::time::Instant>,
    ) -> Result<Vec<u8>> {
        let mut command = self.remote_command(host, args)?;
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
        command.stdin(match stdin {
            Some(path) => Stdio::from(
                std::fs::File::open(path).with_context(|| format!("open {}", path.display()))?,
            ),
            None => Stdio::null(),
        });
        let output = match deadline {
            Some(deadline) => output_before(command, deadline)?,
            None => command
                .output()
                .with_context(|| format!("failed to reach cloud host `{host}`"))?,
        };
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            if ssh_connection_failed(&output.status) {
                return Err(SshDropped(format!(
                    "lost the connection to cloud host `{host}`: {stderr}"
                ))
                .into());
            }
            bail!(
                "remote `jcode {}` on `{host}` failed ({}):\n{stderr}",
                args.iter().take(2).copied().collect::<Vec<_>>().join(" "),
                output.status,
            );
        }
        Ok(output.stdout)
    }
}

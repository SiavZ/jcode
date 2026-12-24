// Purpose: Exchange credentials with the host over the stdin and stdout of an SSH command.
// Invariants: Credentials never appear in arguments or logs.
// Outbound module/file tree:
// src/cli/cloud_move/transport/credentials.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/auth/transfer.rs
// ├── crates/jcode-base/src/logging.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── src/cli/cloud_move.rs
// ├── src/cli/cloud_move/transport.rs
// └── src/cli/cloud_move/transport/retry.rs
use anyhow::{Context, Result, bail};
use std::io::{Read, Write};
use std::process::Stdio;

use super::super::CloudAccount;
use super::Target;
use super::retry::{SshDropped, ssh_connection_failed};
use crate::auth::transfer;

impl Target {
    /// Same private channel as [`Self::exchange_credentials`], for the router
    /// bundle. Remote stderr is discarded and output is not expected.
    pub(in crate::cli::cloud_move) fn send_router_credentials(
        &self,
        host: &str,
        payload: &[u8],
    ) -> Result<()> {
        let mut command = self.remote_command(host, &["cloud", "router-credentials"])?;
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let mut child = command
            .spawn()
            .context("start private router credential transfer")?;
        let written = child
            .stdin
            .take()
            .context("router credential stdin")?
            .write_all(payload);
        let status = child
            .wait()
            .context("wait for router credential transfer")?;
        // A dropped connection also breaks the pipe, so the status decides.
        if ssh_connection_failed(&status) {
            return Err(SshDropped(format!(
                "lost the connection to cloud host `{host}` during provider key transfer"
            ))
            .into());
        }
        if written.is_err() || !status.success() {
            bail!("provider key transfer failed ({status}); the session was not moved");
        }
        Ok(())
    }

    /// Secrets travel only in an SSH pipe, never argv, a temporary file, or the
    /// session archive. Discard remote stderr: even a broken transport must not
    /// reflect a credential into the local transcript or logs.
    pub(in crate::cli::cloud_move) fn exchange_credentials(
        &self,
        host: &str,
        account: &CloudAccount,
        payload: Option<&[u8]>,
    ) -> Result<Vec<u8>> {
        self.exchange_pinned_credentials(host, account, payload, None)
    }

    pub(in crate::cli::cloud_move) fn exchange_pinned_credentials(
        &self,
        host: &str,
        account: &CloudAccount,
        payload: Option<&[u8]>,
        expected_pin: Option<&crate::auth::AccountPin>,
    ) -> Result<Vec<u8>> {
        let expected = expected_pin.map(serde_json::to_string).transpose()?;
        let mut args = vec![
            "cloud",
            "credentials",
            "--provider",
            account.provider.as_str(),
            "--account",
            account.label.as_str(),
        ];
        if payload.is_none() {
            args.push("--export");
        }
        if let Some(expected) = expected.as_deref() {
            args.extend(["--expected-pin", expected]);
        }
        let mut command = self.remote_command(host, &args)?;
        command.stdin(if payload.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        });
        command.stdout(Stdio::piped()).stderr(Stdio::null());
        let mut child = command
            .spawn()
            .context("start private cloud credential transfer")?;
        let result = std::thread::scope(|scope| -> Result<Vec<u8>> {
            let writer = if let Some(bytes) = payload {
                let mut stdin = child.stdin.take().context("piped credential stdin")?;
                Some(scope.spawn(move || stdin.write_all(bytes)))
            } else {
                None
            };
            let mut bytes = Vec::new();
            child
                .stdout
                .take()
                .context("cloud credential stdout")?
                .take((transfer::MAX_TRANSFER_BYTES + 1) as u64)
                .read_to_end(&mut bytes)
                .map_err(|_| anyhow::anyhow!("could not read cloud credential response"))?;
            if bytes.len() > transfer::MAX_TRANSFER_BYTES {
                kill_credential_child(&mut child);
                bail!("cloud credential response exceeds the size limit");
            }
            let written = match writer {
                Some(writer) => writer
                    .join()
                    .map_err(|_| anyhow::anyhow!("cloud credential writer failed"))?,
                None => Ok(()),
            };
            let status = child.wait().context("wait for cloud credential transfer")?;
            // A dropped connection also breaks the pipe, so check it first.
            if ssh_connection_failed(&status) {
                return Err(SshDropped(format!(
                    "lost the connection to cloud host `{host}` during credential transfer"
                ))
                .into());
            }
            written.map_err(|_| anyhow::anyhow!("could not send cloud credentials"))?;
            if !status.success() {
                bail!(
                    "cloud credential transfer failed ({status}); destination credentials were not accepted"
                );
            }
            if payload.is_some() && !bytes.is_empty() {
                bail!("unexpected cloud credential import response");
            }
            Ok(bytes)
        });
        if result.is_err() {
            kill_credential_child(&mut child);
            if let Err(error) = child.wait() {
                crate::logging::info(&format!(
                    "cloud move: credential child cleanup wait failed: {error}"
                ));
            }
        }
        result
    }
}

/// Cleanup is best effort after the primary credential error, but never silent.
fn kill_credential_child(child: &mut std::process::Child) {
    if let Err(error) = child.kill() {
        crate::logging::info(&format!(
            "cloud move: credential child cleanup kill failed: {error}"
        ));
    }
}

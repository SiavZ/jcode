// Purpose: Construct SSH invocations and run bounded login, status and import tasks with cancellation.
// Invariants: Validate host and paths, transmit sensitive payloads only through stdin and bound input and output.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/auth_remote/command.rs
// ├── crates/jcode-base/src/auth/transfer.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/command/reply.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/command/tests.rs
// ├── crates/jcode-tui/src/tui/connection.rs
// ├── external: ssh [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/auth_remote/command.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/command/tests.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/onboarding.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/poll.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/private_input.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/start.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/tests.rs
// └── crates/jcode-tui/src/tui/app/auth_remote/tests/imports.rs
//! Scriptable SSH login transport. Secret payloads only cross stdin, never argv.
use crate::auth::transfer::{
    CredentialTransfer, MAX_TRANSFER_BYTES, TransferProvider, export_local,
};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::oneshot;

const OUTPUT_LIMIT: usize = 64 * 1024;
pub(super) const INPUT_LIMIT: usize = 16 * 1024;
mod reply;
use reply::parse_reply;
#[cfg(test)]
use reply::parse_status;

pub(super) use reply::{Operation, ProviderStatus, Reply};

#[derive(Clone)]
pub(super) struct Target {
    host: String,
    binary: String,
    cwd: Option<String>,
    socket: Option<String>,
    account_label: Option<String>,
}

impl Target {
    pub(super) fn host(&self) -> &str {
        &self.host
    }

    pub(super) fn from_env() -> Result<Self, &'static str> {
        let host = crate::tui::ssh_remote_host().ok_or("SSH host is not configured")?;
        let target = Self {
            host,
            binary: jcode_env::var("JCODE_SSH_BINARY").unwrap_or_else(|_| "jcode".into()),
            cwd: jcode_env::var("JCODE_SSH_WORKING_DIR").ok(),
            socket: jcode_env::var("JCODE_SSH_SERVER_SOCKET").ok(),
            account_label: None,
        };
        if target.host.starts_with('-')
            || target.host.chars().any(char::is_whitespace)
            || [&target.host, &target.binary]
                .into_iter()
                .chain(target.cwd.iter())
                .chain(target.socket.iter())
                .any(|value| value.is_empty() || value.chars().any(char::is_control))
        {
            return Err("Invalid SSH login configuration");
        }
        Ok(target)
    }

    pub(super) fn with_account_label(mut self, label: &str) -> Self {
        self.account_label = Some(label.to_string());
        self
    }

    fn command(&self, provider: &str, flow: &str, operation: Operation) -> tokio::process::Command {
        let quote = |value: &str| format!("'{}'", value.replace('\'', "'\\''"));
        let socket = self
            .socket
            .as_deref()
            .map_or_else(String::new, |v| format!(" --socket {}", quote(v)));
        let cwd = self
            .cwd
            .as_deref()
            .map(|v| format!(" --cwd {}", quote(v)))
            .unwrap_or_default();
        let mut command = jcode_env::tokio_command("ssh");
        command.args([
            "-T",
            "-o",
            "BatchMode=yes",
            "-o",
            "StrictHostKeyChecking=yes",
            "-o",
            "ForwardAgent=no",
            "-o",
            "ClearAllForwardings=yes",
            "-o",
            "PermitLocalCommand=no",
            "-o",
            "ForkAfterAuthentication=no",
            "-o",
            "StdinNull=no",
            "-o",
            "RemoteCommand=none",
            "-o",
            "SessionType=default",
            "-o",
            "ControlMaster=no",
            "-S",
            "none",
            "-o",
            "ConnectTimeout=20",
            "-o",
            "ServerAliveInterval=15",
            "-o",
            "ServerAliveCountMax=2",
        ]);
        let action = if operation == Operation::Status {
            "auth status --json".to_string()
        } else if operation == Operation::Import {
            format!("auth import --provider {} --stdin --json", quote(provider))
        } else {
            // Only Begin accepts --account. Completion and cancellation use
            // the account pinned in the remote flow, and reject --account.
            let account = if operation == Operation::Begin {
                self.account_label
                    .as_deref()
                    .map(|label| format!(" --account {}", quote(label)))
                    .unwrap_or_default()
            } else {
                String::new()
            };
            format!(
                "login --provider {} --no-browser --json --flow-id {} {}{account}",
                quote(provider),
                quote(flow),
                operation.flag(),
            )
        };
        command.arg("--").arg(&self.host).arg(format!(
            "PATH=\"$HOME/.local/bin:$HOME/.cargo/bin:$PATH\"; export PATH; exec {} --no-update --no-selfdev{socket}{cwd} {action}",
            quote(&self.binary),
        ));
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        command
    }
}
// Not Debug or Clone. Keep the base export's private buffer alive only for stdin.
enum Payload {
    Login(String),
    Import(CredentialTransfer),
}

impl Payload {
    fn as_bytes(&self) -> &[u8] {
        match self {
            Self::Login(value) => value.as_bytes(),
            Self::Import(value) => value.as_bytes(),
        }
    }
}

async fn execute(
    target: &Target,
    provider: &str,
    flow: &str,
    operation: Operation,
    payload: Option<Payload>,
    cancel: &mut oneshot::Receiver<()>,
) -> Result<Reply, &'static str> {
    let mut child = target
        .command(provider, flow, operation)
        .spawn()
        .map_err(|_| "Could not start SSH login")?;
    let mut stdin = child.stdin.take().ok_or("SSH login stdin unavailable")?;
    let stdout = child.stdout.take().ok_or("SSH login stdout unavailable")?;
    let timeout = if operation == Operation::Complete {
        Duration::from_secs(900)
    } else {
        Duration::from_secs(120)
    };
    let exchange = async {
        if let Some(payload) = payload {
            let limit = if operation == Operation::Import {
                MAX_TRANSFER_BYTES
            } else {
                INPUT_LIMIT
            };
            if payload.as_bytes().len() > limit {
                return Err("Login input is too long");
            }
            stdin
                .write_all(payload.as_bytes())
                .await
                .map_err(|_| "Could not send remote login input")?;
        }
        stdin
            .shutdown()
            .await
            .map_err(|_| "Could not finish remote login input")?;
        drop(stdin);
        let mut bytes = Vec::new();
        stdout
            .take((OUTPUT_LIMIT + 1) as u64)
            .read_to_end(&mut bytes)
            .await
            .map_err(|_| "Could not read remote login response")?;
        if bytes.len() > OUTPUT_LIMIT {
            return Err("Remote login response exceeded size limit");
        }
        let status = child
            .wait()
            .await
            .map_err(|_| "Could not wait for SSH login")?;
        let reply = parse_reply(&bytes, operation, provider);
        if !status.success() {
            // Tokens are saved and success is emitted before CLI validation.
            if matches!(reply, Ok(Reply::Authenticated { .. })) {
                return Ok(Reply::Authenticated {
                    validation_warning: true,
                });
            }
            if operation == Operation::Status {
                return Err(
                    "Could not read remote auth status. Check remote Jcode version and SSH access.",
                );
            }
            if operation == Operation::Import {
                return Err(
                    "Remote credential import was rejected or SSH failed. Existing remote credentials are never overwritten. Check remote Jcode version and SSH access.",
                );
            }
            return Err(
                "Remote login was rejected or SSH failed. Check the callback, remote Jcode version, and SSH access, then retry.",
            );
        }
        reply
    };
    let result = tokio::select! {
        _ = cancel => Err("cancelled"),
        result = tokio::time::timeout(timeout, exchange) => result.unwrap_or(Err("Remote login timed out")),
    };
    // Includes cancellation, limits and timeout: kill AND reap, not just drop a PID.
    if result.is_err() {
        let _ = child.kill().await;
    }
    result
}

pub(super) struct Task {
    cancel: Option<oneshot::Sender<()>>,
    pub(super) reply: oneshot::Receiver<Result<Reply, &'static str>>,
}

pub(super) fn cleanup_detached(target: Target, provider: String, flow: String) {
    if let Ok(runtime) = tokio::runtime::Handle::try_current() {
        runtime.spawn(async move {
            let (_keepalive, mut never_cancel) = oneshot::channel();
            let _ = execute(
                &target,
                &provider,
                &flow,
                Operation::Cancel,
                None,
                &mut never_cancel,
            )
            .await;
        });
    }
}

impl Task {
    #[cfg(test)]
    pub(super) fn ready(result: Result<Reply, &'static str>) -> Self {
        let (sender, reply) = oneshot::channel();
        let _ = sender.send(result);
        Self {
            cancel: None,
            reply,
        }
    }

    pub(super) fn spawn(
        target: Target,
        provider: String,
        flow: String,
        operation: Operation,
        payload: Option<String>,
    ) -> Self {
        let (cancel_tx, mut cancel_rx) = oneshot::channel();
        let (reply_tx, reply) = oneshot::channel();
        tokio::spawn(async move {
            // This operation is created only by the explicit private confirmation
            // handler, never by startup, provider discovery, or the login picker.
            let payload = if operation == Operation::Import {
                if !matches!(
                    cancel_rx.try_recv(),
                    Err(oneshot::error::TryRecvError::Empty)
                ) {
                    let _ = reply_tx.send(Err("cancelled"));
                    return;
                }
                let exported = provider
                    .parse::<TransferProvider>()
                    .ok()
                    .and_then(|provider| export_local(provider).ok());
                let Some(exported) = exported else {
                    let _ = reply_tx.send(Err("Could not export the selected local account. No credentials were sent. Check the local provider login and retry with explicit confirmation."));
                    return;
                };
                Some(Payload::Import(exported))
            } else if operation == Operation::Status {
                // A status lookup can never send caller input or export local auth.
                None
            } else {
                payload.map(Payload::Login)
            };
            let mut result = execute(
                &target,
                &provider,
                &flow,
                operation,
                payload,
                &mut cancel_rx,
            )
            .await;
            if matches!(result, Err("cancelled"))
                && !matches!(operation, Operation::Import | Operation::Status)
            {
                let (_keepalive, mut never_cancel) = oneshot::channel();
                result = execute(
                    &target,
                    &provider,
                    &flow,
                    Operation::Cancel,
                    None,
                    &mut never_cancel,
                )
                .await;
            }
            let _ = reply_tx.send(result);
        });
        Self {
            cancel: Some(cancel_tx),
            reply,
        }
    }

    pub(super) fn cancel(&mut self) {
        if let Some(cancel) = self.cancel.take() {
            let _ = cancel.send(());
        }
    }
}

impl Drop for Task {
    fn drop(&mut self) {
        self.cancel();
    }
}

#[cfg(test)]
mod tests;

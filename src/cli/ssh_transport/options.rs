// Purpose: Validate the host and build the SSH command.
// Invariants: A host or path that could inject an option or shell code is rejected or quoted.
// Outbound module/file tree:
// src/cli/ssh_transport/options.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: tokio [runtime]
// ├── src/cli/cloud_ephemeral.rs
// └── src/cli/cloud_managed.rs
use anyhow::{Result, bail};
use tokio::process::Command;

#[derive(Clone)]
pub(super) struct SshOptions {
    pub(super) host: String,
    remote_binary: String,
    pub(super) daemon_socket: Option<String>,
    pub(super) working_dir: Option<String>,
}

impl SshOptions {
    pub(super) fn new(host: &str, remote_binary: &str) -> Result<Self> {
        let valid_user = |s: &str| {
            !s.is_empty()
                && !s.starts_with('-')
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
        };
        let hostname = match host.split_once('@') {
            Some((user, hostname)) if valid_user(user) => hostname,
            Some(_) => bail!("invalid SSH user in host"),
            None => host,
        };
        if hostname.is_empty()
            || hostname.starts_with('-')
            || !hostname
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_.-:[]%".contains(&b))
        {
            bail!("invalid SSH host: use a configured alias, hostname, or user@host");
        }
        if remote_binary.is_empty()
            || remote_binary.starts_with('-')
            || remote_binary.chars().any(char::is_control)
        {
            bail!(
                "remote binary must be an executable name or literal path without control characters"
            );
        }
        Ok(Self {
            host: host.into(),
            remote_binary: remote_binary.into(),
            daemon_socket: None,
            working_dir: None,
        })
    }

    pub(super) fn command(&self) -> Command {
        let mut command = jcode_env::tokio_command("ssh");
        let mut managed_config = false;
        if let Some(id) = super::super::cloud_ephemeral::host_id(&self.host) {
            // The caller validates/prepares this private config before connecting.
            // Never fall through to the persistent host's SSH identity.
            if let Ok(path) = super::super::cloud_ephemeral::ssh_config_path(id) {
                command.arg("-F").arg(path);
            }
        } else if super::super::cloud_managed::is_managed(&self.host)
            && let Ok(args) = super::super::cloud_managed::ssh_args()
        {
            command.args(args);
            managed_config = true;
        }
        configure_transport(&mut command, managed_config);
        let binary = format!("'{}'", self.remote_binary.replace('\'', "'\\''"));
        let socket = self
            .daemon_socket
            .as_ref()
            .map(|socket| format!(" --socket '{}'", socket.replace('\'', "'\\''")))
            .unwrap_or_default();
        let cwd = self
            .working_dir
            .as_ref()
            .map(|path| format!(" --cwd '{}'", path.replace('\'', "'\\''")))
            .unwrap_or_default();
        let remote = format!(
            "PATH=\"$HOME/.local/bin:$HOME/.cargo/bin:$PATH\"; export PATH; exec {binary} --no-update --no-selfdev{socket}{cwd} server stdio"
        );
        command.arg("--").arg(&self.host).arg(remote);
        command
    }
}

pub(super) fn configure_transport(command: &mut Command, managed_config: bool) {
    command.args([
        "-T",
        "-C",
        "-o",
        "BatchMode=yes",
        "-o",
        "StrictHostKeyChecking=yes",
        "-o",
        "ForwardAgent=no",
        "-o",
        "ClearAllForwardings=yes",
        "-o",
        "ServerAliveInterval=15",
        "-o",
        "ServerAliveCountMax=2",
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
        "-o",
        "ControlPersist=no",
        "-o",
        "ConnectTimeout=30",
    ]);
    // Only the generated managed config has an account/API-scoped path in
    // a private directory. Borrow an existing master, never create one or
    // send it exit/stop commands. The owned child is just its session client.
    // With no master, ControlMaster=no falls back to an owned direct SSH.
    // Compression on a borrowed master is determined when it was created.
    if !managed_config {
        command.args(["-S", "none"]);
    }
}

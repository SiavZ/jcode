// Purpose: Validate SSH targets and construct commands for independent connections, shared channels and remote scripts.
// Invariants: Reject invalid host and user forms before spawning. Explicit identities and known-host files are passed as SSH options.
// Outbound module/file tree:
// crates/jcode-sdk/src/ssh/options.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-sdk/src/client/types.rs
// ├── crates/jcode-sdk/src/errors.rs
// ├── crates/jcode-sdk/src/process.rs
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-sdk/src/ssh/options.rs
// ├── crates/jcode-sdk/src/native_ssh.rs
// ├── crates/jcode-sdk/src/shared_ssh_tests.rs
// ├── crates/jcode-sdk/src/ssh.rs
// ├── crates/jcode-sdk/src/ssh/tests.rs
// └── crates/jcode-sdk/src/ssh_integration_tests.rs
use super::*;

/// Connect to the user's persistent native harness on an SSH host.
///
/// The remote installation must support `jcode api --stdio`. No software is
/// installed or updated. Unknown host keys must first be verified using SSH.
/// The remote login shell must accept POSIX shell syntax. Authentication uses
/// system SSH config, keys and agent, without password/host-key prompts. SSH
/// forwarding, connection multiplexing and configured local commands are disabled
/// so the SDK owns exactly one foreground SSH connection.
///
/// ```no_run
/// use jcode_sdk::{JcodeClient, SshConnectOptions};
/// let client = JcodeClient::connect_ssh(SshConnectOptions::new("desktop"))?;
/// let sessions = client.list_sessions()?;
/// // Dropping the last clone closes SSH, not the remote shared daemon.
/// drop(client);
/// # Ok::<(), jcode_sdk::Error>(())
/// ```
#[derive(Debug, Clone)]
pub struct SshConnectOptions {
    /// SSH config alias, hostname, IP address, or `user@host`. Not a shell command.
    pub host: String,
    /// Override the port from SSH config.
    pub port: Option<u16>,
    /// Override the user from SSH config. Do not also put a user in `host`.
    pub user: Option<String>,
    /// Remote executable name or literal path (no shell expansion).
    pub remote_binary: String,
    /// Total SSH startup and API handshake deadline, independent of request_timeout.
    pub connect_timeout: Duration,
    pub client_name: String,
    /// Desktop inline response rendering capability, false for other clients.
    pub supports_user_response: bool,
    /// Opt in only with an isolated inline HTML renderer.
    pub supports_inline_html: bool,
    pub request_timeout: Option<Duration>,
    /// Private key used exclusively for this connection (`IdentitiesOnly`).
    /// Managed hosts authorize a fresh key per connection, so agent and
    /// configured identities are never offered.
    pub identity_file: Option<std::path::PathBuf>,
    /// Pinned host keys. When set, the user's and system known_hosts files are
    /// not consulted, and an unknown or changed host key fails the connection.
    pub known_hosts_file: Option<std::path::PathBuf>,
    /// Ignore `~/.ssh/config` and the system SSH config (`-F /dev/null`). The
    /// destination must then be a literal hostname or address.
    pub isolated_config: bool,
}

impl Default for SshConnectOptions {
    fn default() -> Self {
        let defaults = ConnectOptions::default();
        Self {
            host: String::new(),
            port: None,
            user: None,
            remote_binary: "jcode".into(),
            connect_timeout: Duration::from_secs(30),
            client_name: defaults.client_name,
            supports_user_response: false,
            supports_inline_html: false,
            request_timeout: defaults.request_timeout,
            identity_file: None,
            known_hosts_file: None,
            isolated_config: false,
        }
    }
}

impl SshConnectOptions {
    pub fn new(host: impl Into<String>) -> Self {
        Self {
            host: host.into(),
            ..Self::default()
        }
    }

    pub(super) fn validate(&self) -> Result<()> {
        let invalid = |message| Error::new(ErrorKind::InvalidOption, message);
        // OpenSSH may interpolate %h/%r into configured ProxyCommand shells.
        // Validate even though Command itself does not invoke a local shell.
        let valid_user = |s: &str| {
            !s.is_empty()
                && !s.starts_with('-')
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
        };
        let host = match self.host.split_once('@') {
            Some((user, host)) if valid_user(user) && self.user.is_none() => host,
            Some(_) => {
                return Err(invalid(
                    "SSH host must be a hostname or user@hostname; do not specify the user twice",
                ));
            }
            None => self.host.as_str(),
        };
        if host.is_empty()
            || host.starts_with('-')
            || !host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_.-:[]%".contains(&b))
        {
            return Err(invalid(
                "invalid SSH host: use an SSH alias, hostname, or IP address, not options or a command",
            ));
        }
        if self.user.as_deref().is_some_and(|s| !valid_user(s)) {
            return Err(invalid("invalid SSH user"));
        }
        if self.port == Some(0) {
            return Err(invalid("SSH port must be between 1 and 65535"));
        }
        if self.remote_binary.is_empty()
            || self.remote_binary.starts_with('-')
            || self.remote_binary.chars().any(char::is_control)
        {
            return Err(invalid(
                "remote_binary must be an executable name or literal path without control characters",
            ));
        }
        for (name, path) in [
            ("identity_file", &self.identity_file),
            ("known_hosts_file", &self.known_hosts_file),
        ] {
            if let Some(path) = path {
                let text = path.to_string_lossy();
                // OpenSSH expands % and ~ tokens in these options.
                if !path.is_absolute() || text.contains('%') || text.chars().any(char::is_control) {
                    return Err(invalid(match name {
                        "identity_file" => {
                            "identity_file must be an absolute path without % or control characters"
                        }
                        _ => {
                            "known_hosts_file must be an absolute path without % or control characters"
                        }
                    }));
                }
            }
        }
        if self.connect_timeout.is_zero() || self.connect_timeout > Duration::from_secs(3600) {
            return Err(invalid(
                "SSH connect_timeout must be greater than zero and at most one hour",
            ));
        }
        // Keep the first frame below pipe capacity so even a stalled SSH
        // process cannot block the hello write before its timed reply wait.
        if self.client_name.len() > 1024
            || serde_json::to_string(&self.client_name).map_or(true, |s| s.len() > 2048)
        {
            return Err(invalid("SSH client_name must be at most 1024 bytes"));
        }
        Ok(())
    }

    pub(crate) fn command(&self) -> Result<Command> {
        self.command_with_control(None)
    }

    pub(super) fn command_with_control(
        &self,
        control: Option<(&std::path::Path, bool)>,
    ) -> Result<Command> {
        let remote = format!(
            "PATH=\"$HOME/.local/bin:$HOME/.cargo/bin:$PATH\"; export PATH; exec {} --no-update api --stdio",
            shell_quote(&self.remote_binary)
        );
        self.command_for(control, &remote)
    }

    pub(super) fn command_for(
        &self,
        control: Option<(&std::path::Path, bool)>,
        remote: &str,
    ) -> Result<Command> {
        self.validate()?;
        let mut command = jcode_env::command("ssh");
        crate::process::no_console_window(&mut command);
        if self.isolated_config {
            command.args(["-F", "/dev/null"]);
        }
        if let Some(identity) = &self.identity_file {
            command
                .arg("-o")
                .arg(format!("IdentityFile={}", identity.display()))
                .args(["-o", "IdentitiesOnly=yes", "-o", "IdentityAgent=none"]);
        }
        if let Some(known) = &self.known_hosts_file {
            command
                .arg("-o")
                .arg(format!("UserKnownHostsFile={}", known.display()))
                .args([
                    "-o",
                    "GlobalKnownHostsFile=/dev/null",
                    "-o",
                    "UpdateHostKeys=no",
                ]);
        }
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
        ]);
        command
            .arg("-o")
            .arg(if control.is_some_and(|(_, master)| master) {
                "SessionType=none"
            } else {
                "SessionType=default"
            });
        if let Some((path, master)) = control {
            command.arg("-o").arg(if master {
                "ControlMaster=yes"
            } else {
                "ControlMaster=no"
            });
            command
                .args(["-o", "ControlPersist=no", "-S"])
                .arg(path.to_string_lossy().replace('%', "%%"));
            if !master {
                // OpenSSH normally falls back to a new connection if multiplexing
                // fails. Never invoke the user's costly SSH/SSM proxy in that case.
                command.args(["-o", "ProxyCommand=/bin/false", "-o", "ProxyJump=none"]);
            }
        } else {
            command.args(["-o", "ControlMaster=no", "-S", "none"]);
        }
        command.arg("-o").arg(format!(
            "ConnectTimeout={}",
            self.connect_timeout.as_secs().max(1)
        ));
        if let Some(port) = self.port {
            command.arg("-p").arg(port.to_string());
        }
        if let Some(user) = &self.user {
            command.arg("-l").arg(user);
        }
        // SSH joins remote arguments into shell source. Supply exactly one;
        // callers quote the executable as a literal POSIX shell word.
        command.arg("--").arg(&self.host);
        if !control.is_some_and(|(_, master)| master) {
            command.arg(remote);
        }
        Ok(command)
    }
}

pub(crate) fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

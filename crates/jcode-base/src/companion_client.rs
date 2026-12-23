// Purpose: Send tagged desktop requests over the local companion socket from blocking or asynchronous callers.
// Invariants: Filter runtime environment keys in both directions. Bound socket waits and keep contextual spawns distinct from legacy requests.
// Outbound module/file tree:
// crates/jcode-base/src/companion_client.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/companion_client/tests.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-terminal-launch/src/lib.rs
// ├── crates/jcode-transport/src/lib.rs
// ├── external: Jcode companion [runtime]
// ├── external: open [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/companion_client.rs
// ├── crates/jcode-app-core/src/server/power_activity.rs
// ├── crates/jcode-app-core/src/tool/browser/firefox.rs
// ├── crates/jcode-base/src/auth/antigravity/login.rs
// ├── crates/jcode-base/src/auth/gemini/login.rs
// ├── crates/jcode-base/src/auth/google/login.rs
// ├── crates/jcode-base/src/auth/oauth/claude_login.rs
// ├── crates/jcode-base/src/auth/oauth/openai_login_helpers.rs
// ├── crates/jcode-base/src/companion_client/tests.rs
// ├── crates/jcode-base/src/gmail/transport.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-base/src/terminal_launch.rs
// ├── crates/jcode-companion/src/server.rs
// ├── crates/jcode-companion/src/server/terminal.rs
// ├── crates/jcode-companion/src/server/tests.rs
// └── src/cli/commands/live_session.rs
//! Client for `jcode companion`, the per-login helper that owns desktop-only
//! actions: opening URLs and files, spawning terminal windows, the lid-close
//! override and global voice.
//!
//! The server and agent runtime never need a screen, keyboard, microphone or
//! lid. When they want one of those effects they ask the companion over a
//! local socket. A headless or remote server simply has no companion, and the
//! caller falls back to its built-in local behavior (or reports that nothing
//! could be shown).
//!
//! Wire format: one JSON [`CompanionRequest`] per line, answered by one JSON
//! [`CompanionResponse`] line.

use jcode_terminal_launch::RUNTIME_ENV_VARS;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::Duration;

/// Bumped when a request's meaning changes incompatibly.
pub const PROTOCOL_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum CompanionRequest {
    /// Liveness and capability probe.
    Status,
    /// Open a URL or local path with the user's default application.
    Open { target: String },
    /// Show a local path in the file manager.
    Reveal { path: PathBuf },
    /// Run a program in a new terminal window.
    SpawnTerminal {
        program: PathBuf,
        args: Vec<String>,
        cwd: PathBuf,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session_id: Option<String>,
        /// `JCODE_SPAWN_*`-style metadata exported to hooks and the terminal.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        env: Vec<(String, String)>,
        /// Terminal env of the client that asked (tmux, zellij, ...), so the
        /// window lands in the terminal the user is attached to.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        client_terminal_env: Vec<(String, String)>,
    },
    /// Runtime-context spawns use a distinct operation so an older companion
    /// rejects the request instead of accepting and silently dropping identity.
    SpawnTerminalWithRuntime {
        program: PathBuf,
        args: Vec<String>,
        cwd: PathBuf,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session_id: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        env: Vec<(String, String)>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        client_terminal_env: Vec<(String, String)>,
        #[serde(default)]
        fresh_spawn: bool,
        #[serde(default, with = "runtime_env_wire")]
        runtime_env: Vec<(String, String)>,
    },
    /// Whether any session is actively working. The companion applies the
    /// configured lid-close override while this is true.
    PowerActivity { active: bool },
}

impl CompanionRequest {
    /// Build the wire-compatible terminal request, retaining the original
    /// operation for callers without explicit runtime context.
    pub fn spawn_terminal(
        command: &jcode_terminal_launch::TerminalCommand,
        cwd: &std::path::Path,
    ) -> Self {
        let runtime_env = command
            .runtime_env
            .iter()
            .filter(|(key, _)| RUNTIME_ENV_VARS.contains(&key.as_str()))
            .cloned()
            .collect::<Vec<_>>();
        if runtime_env.is_empty() {
            Self::SpawnTerminal {
                program: command.program.clone(),
                args: command.args.clone(),
                cwd: cwd.to_path_buf(),
                title: command.title.clone(),
                kind: command.kind.clone(),
                session_id: command.session_id.clone(),
                env: command.extra_env.clone(),
                client_terminal_env: command.client_terminal_env.clone(),
            }
        } else {
            Self::SpawnTerminalWithRuntime {
                program: command.program.clone(),
                args: command.args.clone(),
                cwd: cwd.to_path_buf(),
                title: command.title.clone(),
                kind: command.kind.clone(),
                session_id: command.session_id.clone(),
                env: command.extra_env.clone(),
                client_terminal_env: command.client_terminal_env.clone(),
                fresh_spawn: command.fresh_spawn,
                runtime_env,
            }
        }
    }
}

mod runtime_env_wire {
    use jcode_terminal_launch::RUNTIME_ENV_VARS;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S>(env: &[(String, String)], serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let filtered = env
            .iter()
            .filter(|(key, _)| RUNTIME_ENV_VARS.contains(&key.as_str()))
            .collect::<Vec<_>>();
        filtered.serialize(serializer)
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<Vec<(String, String)>, D::Error>
    where
        D: Deserializer<'de>,
    {
        Ok(Vec::<(String, String)>::deserialize(deserializer)?
            .into_iter()
            .filter(|(key, _)| RUNTIME_ENV_VARS.contains(&key.as_str()))
            .collect())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompanionResponse {
    pub ok: bool,
    /// Human-readable result, e.g. which opener ran, or the error.
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub protocol: u32,
    /// Capabilities this companion handles, e.g. `open`, `voice`, `lid`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub capabilities: Vec<String>,
}

impl CompanionResponse {
    pub fn ok(message: impl Into<String>) -> Self {
        Self {
            ok: true,
            message: message.into(),
            protocol: PROTOCOL_VERSION,
            capabilities: Vec::new(),
        }
    }

    pub fn error(message: impl Into<String>) -> Self {
        Self {
            ok: false,
            message: message.into(),
            protocol: PROTOCOL_VERSION,
            capabilities: Vec::new(),
        }
    }
}

/// Error suffix for a request whose feature is off in `[companion]` config.
/// Clients treat it like an absent companion.
pub const DISABLED_SUFFIX: &str = "is disabled in [companion] config";

/// `$JCODE_COMPANION_SOCKET`, else `jcode-companion.sock` in the runtime dir.
pub fn socket_path() -> PathBuf {
    if let Some(path) = jcode_env::var_os("JCODE_COMPANION_SOCKET") {
        return PathBuf::from(path);
    }
    crate::storage::runtime_dir().join("jcode-companion.sock")
}

/// Why a request did not complete.
#[derive(Debug)]
pub enum CompanionError {
    /// No companion is listening. Callers should use their local fallback.
    Unavailable,
    /// The companion handled the request and reported a failure.
    Failed(String),
    /// The connection broke mid-request.
    Io(std::io::Error),
}

impl std::fmt::Display for CompanionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unavailable => f.write_str("jcode companion is not running"),
            Self::Failed(message) => f.write_str(message),
            Self::Io(error) => write!(f, "jcode companion connection failed: {error}"),
        }
    }
}

impl std::error::Error for CompanionError {}

/// Send one request and wait for the reply. Blocking, bounded by `timeout`.
pub fn request(
    request: &CompanionRequest,
    timeout: Duration,
) -> Result<CompanionResponse, CompanionError> {
    request_at(&socket_path(), request, timeout)
}

pub fn request_at(
    path: &std::path::Path,
    request: &CompanionRequest,
    timeout: Duration,
) -> Result<CompanionResponse, CompanionError> {
    let run = || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(CompanionError::Io)?
            .block_on(request_at_async(path, request, timeout))
    };
    // Synchronous login and terminal hooks also run from inside Tokio.
    // Entering another runtime on that thread would panic.
    if tokio::runtime::Handle::try_current().is_ok() {
        return std::thread::scope(|scope| {
            std::thread::Builder::new()
                .spawn_scoped(scope, run)
                .map_err(CompanionError::Io)?
                .join()
                .map_err(|_| {
                    CompanionError::Io(std::io::Error::other("companion request panicked"))
                })?
        });
    }
    run()
}

async fn request_at_async(
    path: &std::path::Path,
    request: &CompanionRequest,
    timeout: Duration,
) -> Result<CompanionResponse, CompanionError> {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    // Give connect, write, and the complete reply a single deadline. A peer
    // sending partial lines must not restart the timeout with every read.
    let response: CompanionResponse = tokio::time::timeout(timeout, async {
        let mut stream = jcode_transport::Stream::connect(path)
            .await
            .map_err(|_| CompanionError::Unavailable)?;
        let mut line = serde_json::to_vec(request).map_err(|e| CompanionError::Io(e.into()))?;
        line.push(b'\n');
        stream.write_all(&line).await.map_err(CompanionError::Io)?;
        let mut reply = String::new();
        BufReader::new(stream)
            .read_line(&mut reply)
            .await
            .map_err(CompanionError::Io)?;
        serde_json::from_str(reply.trim()).map_err(|error| {
            CompanionError::Io(std::io::Error::new(std::io::ErrorKind::InvalidData, error))
        })
    })
    .await
    .map_err(|_| CompanionError::Io(std::io::ErrorKind::TimedOut.into()))??;
    if response.ok {
        Ok(response)
    } else if response.message.ends_with(DISABLED_SUFFIX) {
        // The user turned this feature off: behave as if no companion runs,
        // so callers use their local fallback.
        Err(CompanionError::Unavailable)
    } else {
        Err(CompanionError::Failed(response.message))
    }
}

/// Send one request without blocking the runtime.
pub async fn request_async(
    request: CompanionRequest,
    timeout: Duration,
) -> Result<CompanionResponse, CompanionError> {
    request_at_async(&socket_path(), &request, timeout).await
}

/// Open a URL for the user: via the companion when one is running, else with
/// this machine's opener. Returns whether something was launched.
///
/// Login flows run in the CLI process, which is usually on the user's desktop,
/// so the local fallback is the common path there.
pub fn open_url(url: &str) -> bool {
    // Never pop real windows (or reach a real companion) from test binaries.
    if crate::auth::running_in_test_harness() {
        return false;
    }
    match request(
        &CompanionRequest::Open {
            target: url.to_string(),
        },
        Duration::from_secs(10),
    ) {
        Ok(_) => true,
        Err(CompanionError::Unavailable) => open::that_detached(url).is_ok(),
        Err(_) => open::that_detached(url).is_ok(),
    }
}

/// Whether a companion answers right now.
pub fn is_running() -> bool {
    request(&CompanionRequest::Status, Duration::from_millis(500)).is_ok()
}

#[cfg(test)]
mod tests;

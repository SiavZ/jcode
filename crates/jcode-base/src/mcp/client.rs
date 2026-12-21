// Purpose: Select and initialize MCP transports, route channel notifications and own backend shutdown.
// Invariants: MCP children receive the effective filtered environment and process cleanup remains owned by the client backend.
// Outbound module/file tree:
// crates/jcode-base/src/mcp/client.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/mcp/channel_project_tests.rs
// ├── crates/jcode-base/src/mcp/child_env.rs
// ├── crates/jcode-base/src/mcp/client/handle.rs
// ├── crates/jcode-base/src/mcp/client/shared_stdio.rs
// ├── crates/jcode-base/src/mcp/client/stdio.rs
// ├── crates/jcode-base/src/mcp/client_pagination_tests.rs
// ├── crates/jcode-base/src/mcp/client_unit_tests.rs
// ├── crates/jcode-base/src/mcp/process_isolation_tests.rs
// ├── crates/jcode-base/src/mcp/project_approval.rs
// ├── crates/jcode-base/src/mcp/protocol.rs
// ├── crates/jcode-base/src/mcp/protocol/load.rs
// ├── crates/jcode-base/src/mcp/protocol/rpc.rs
// ├── crates/jcode-base/src/mcp/remote.rs
// ├── crates/jcode-base/src/mcp/remote/connection.rs
// ├── external: anyhow [runtime]
// ├── external: jcode_build_meta [runtime]
// ├── external: jcode_sys [runtime]
// ├── external: libc [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/mcp/client.rs
// ├── crates/jcode-base/src/mcp/channel_project_tests.rs
// ├── crates/jcode-base/src/mcp/client/handle.rs
// ├── crates/jcode-base/src/mcp/client/stdio.rs
// ├── crates/jcode-base/src/mcp/client_pagination_tests.rs
// ├── crates/jcode-base/src/mcp/client_unit_tests.rs
// ├── crates/jcode-base/src/mcp/manager.rs
// ├── crates/jcode-base/src/mcp/manager/connect.rs
// ├── crates/jcode-base/src/mcp/manager/guidance.rs
// ├── crates/jcode-base/src/mcp/manager/tools.rs
// ├── crates/jcode-base/src/mcp/mod.rs
// ├── crates/jcode-base/src/mcp/pool.rs
// ├── crates/jcode-base/src/mcp/pool/sessions.rs
// ├── crates/jcode-base/src/mcp/process_isolation_tests.rs
// ├── crates/jcode-base/src/mcp/remote/transport_tests.rs
// └── crates/jcode-base/src/mcp/remote_tests.rs

mod handle;
#[cfg(unix)]
mod shared_stdio;
mod stdio;
pub use stdio::interactive_connect;
#[cfg(all(test, unix))]
use stdio::suppress_browser_launch;

#[path = "child_env.rs"]
mod child_env;
#[cfg(test)]
use child_env::is_sensitive_inherited_env_key;
use child_env::mcp_child_env;

#[cfg(all(test, unix))]
#[path = "client_pagination_tests.rs"]
mod pagination_tests;

use super::protocol::*;
use anyhow::{Context, Result};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use tokio::process::Child;
use tokio::sync::{Mutex, mpsc, oneshot};

/// Shared communication handle for an MCP server.
/// Multiple sessions can hold clones of this and send concurrent requests.
/// Request/response correlation by ID ensures no interference.
#[derive(Clone)]
pub struct McpHandle {
    pub(crate) name: String,
    request_id: Arc<AtomicU64>,
    pending: Arc<Mutex<HashMap<u64, oneshot::Sender<JsonRpcResponse>>>>,
    /// Set by the reader on stdout EOF: no reply can arrive, so requests fail fast.
    closed: Arc<AtomicBool>,
    writer_tx: mpsc::Sender<String>,
    server_info: Arc<std::sync::RwLock<Option<ServerInfo>>>,
    instructions: Arc<std::sync::RwLock<Option<String>>>,
    capabilities: Arc<std::sync::RwLock<ServerCapabilities>>,
    tools: Arc<std::sync::RwLock<Vec<McpToolDef>>>,
    /// Reply timeout applied to every request on this server.
    request_timeout: std::time::Duration,
    channel_route: Arc<std::sync::Mutex<ChannelRoute>>,
}

/// Where `notifications/claude/channel` messages go. Messages that arrive
/// before the owning session is known wait in `pending`.
#[derive(Default)]
struct ChannelRoute {
    owner: Option<String>,
    pending: Vec<String>,
    project: Option<(std::path::PathBuf, McpServerConfig)>,
}

impl ChannelRoute {
    fn project_is_current(&self, server: &str) -> bool {
        self.project.as_ref().is_none_or(|(root, config)| {
            let current = super::McpConfig::load_for_dir(Some(root));
            super::McpConfig::project_server_state(root, server)
                == super::ProjectServerState::Approved
                && current.servers.get(server) == Some(config)
                && current
                    .sources
                    .get(server)
                    .is_some_and(|source| super::is_project_mcp_source(source))
        })
    }
}

const CLAUDE_CHANNEL_METHOD: &str = "notifications/claude/channel";

fn publish_channel_message(session_id: &str, notification: String) {
    crate::bus::Bus::global().publish(crate::bus::BusEvent::PeerMessageReceived(
        crate::bus::PeerMessageReceived {
            session_id: session_id.to_string(),
            notification,
        },
    ));
}

/// Render a channel push the way Claude Code shows it to the model, so server
/// instructions that refer to `<channel source=...>` blocks still apply.
fn format_channel_message(server: &str, params: Option<&Value>) -> String {
    let attr = |value: &str| value.replace('&', "&amp;").replace('"', "&quot;");
    let mut tag = format!("<channel source=\"{}\"", attr(server));
    if let Some(meta) = params
        .and_then(|p| p.get("meta"))
        .and_then(Value::as_object)
    {
        for (key, value) in meta {
            let value = value
                .as_str()
                .map_or_else(|| value.to_string(), str::to_string);
            tag.push_str(&format!(" {}=\"{}\"", attr(key), attr(&value)));
        }
    }
    let content = params
        .and_then(|p| p.get("content"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    format!("{tag}>\n{content}\n</channel>")
}

fn handle_server_notification(
    server: &str,
    line: &str,
    capabilities: &std::sync::RwLock<ServerCapabilities>,
    route: &std::sync::Mutex<ChannelRoute>,
) {
    let Ok(message) = serde_json::from_str::<Value>(line) else {
        return;
    };
    if message.get("method").and_then(Value::as_str) != Some(CLAUDE_CHANNEL_METHOD) {
        return;
    }
    if !capabilities
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .is_channel_server()
    {
        crate::logging::warn(&format!(
            "MCP [{server}]: ignoring channel message from a server that did not declare {CLAUDE_CHANNEL_CAPABILITY}"
        ));
        return;
    }
    let notification = format_channel_message(server, message.get("params"));
    let mut route = route
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if !route.project_is_current(server) {
        route.pending.clear();
        crate::logging::warn(
            "MCP channel notification rejected after project approval or configuration changed",
        );
        return;
    }
    match route.owner.clone() {
        Some(owner) => publish_channel_message(&owner, notification),
        None => route.pending.push(notification),
    }
}

pub use super::protocol::{DEFAULT_MCP_REQUEST_TIMEOUT, request_timeout_for};

/// A separate budget for the complete remote connection, including OAuth refresh.
const REMOTE_MCP_HANDSHAKE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// MCP Client - owns the child process and provides shared handles.
/// Only one McpClient exists per MCP server process, but many McpHandle
/// clones can be distributed to different sessions.
pub struct McpClient {
    handle: McpHandle,
    backend: Backend,
    #[cfg(unix)]
    relay: Option<shared_stdio::Relay>,
}

/// What actually carries the JSON-RPC messages for a client.
enum Backend {
    /// Local child process speaking newline-delimited JSON over stdio.
    Stdio(Child),
    /// Attached to an already initialized stdio child in a compatible daemon.
    #[cfg(unix)]
    Peer(tokio::task::AbortHandle),
    /// Remote server over Streamable HTTP or legacy SSE.
    Remote(super::remote::RemoteConnection),
}

impl McpClient {
    /// Connect to an MCP server, inheriting the current process working directory
    pub async fn connect(name: String, config: &McpServerConfig) -> Result<Self> {
        Self::connect_in_dir(name, config, None).await
    }

    /// Connect to an MCP server, optionally running it in `working_dir`.
    ///
    /// The working directory is only applied when it exists; otherwise the
    /// subprocess falls back to inheriting the current process cwd (issue #557).
    pub async fn connect_in_dir(
        name: String,
        config: &McpServerConfig,
        working_dir: Option<&std::path::Path>,
    ) -> Result<Self> {
        Self::connect_inner(name, config, working_dir, false).await
    }

    pub(super) async fn connect_pooled(
        name: String,
        config: &McpServerConfig,
        working_dir: Option<&std::path::Path>,
    ) -> Result<Self> {
        // The shared-stdio socket key uses the process cwd, so share only when
        // the child would run there.
        let in_process_cwd =
            working_dir.is_none_or(|dir| std::env::current_dir().is_ok_and(|cwd| cwd == dir));
        let pooled = config.shared && config.is_stdio() && in_process_cwd;
        Self::connect_inner(name, config, working_dir, pooled).await
    }

    async fn connect_inner(
        name: String,
        config: &McpServerConfig,
        working_dir: Option<&std::path::Path>,
        pooled: bool,
    ) -> Result<Self> {
        if let Some(transport) = config.remote_transport() {
            return Self::connect_remote(name, config, transport).await;
        }
        Self::connect_stdio(name, config, working_dir, pooled).await
    }

    /// Bound discovery, authentication refresh, initialization, fallback and
    /// tool listing together. `timeout_secs` can extend legitimate tool calls,
    /// but must not turn connecting to a remote server into an indefinite wait.
    async fn connect_remote(
        name: String,
        config: &McpServerConfig,
        transport: RemoteTransport,
    ) -> Result<Self> {
        tokio::time::timeout(
            REMOTE_MCP_HANDSHAKE_TIMEOUT,
            Self::connect_remote_handshake(&name, config, transport),
        )
        .await
        .with_context(|| format!("MCP server '{name}' connection timed out after 30s"))?
    }

    /// Connect to a remote (Streamable HTTP or legacy SSE) MCP server. A
    /// Streamable HTTP endpoint that rejects `initialize` with 400/404/405 is
    /// retried once as legacy SSE, mirroring the spec's backwards-compat rule.
    async fn connect_remote_handshake(
        name: &str,
        config: &McpServerConfig,
        transport: RemoteTransport,
    ) -> Result<Self> {
        crate::logging::info(&format!(
            "MCP: Connecting to '{}' ({})",
            name,
            config.display_target()
        ));
        match Self::connect_remote_once(name, config, transport).await {
            Ok(client) => Ok(client),
            Err((err, wants_sse)) if wants_sse && transport == RemoteTransport::StreamableHttp => {
                crate::logging::info(&format!(
                    "MCP: '{}' rejected Streamable HTTP ({:#}); retrying as legacy SSE",
                    name, err
                ));
                Self::connect_remote_once(name, config, RemoteTransport::LegacySse)
                    .await
                    .map_err(|(sse_err, _)| {
                        sse_err.context(format!(
                            "MCP server '{name}' failed over both Streamable HTTP ({err:#}) and SSE"
                        ))
                    })
            }
            Err((err, _)) => Err(err),
        }
    }

    async fn connect_remote_once(
        name: &str,
        config: &McpServerConfig,
        transport: RemoteTransport,
    ) -> std::result::Result<Self, (anyhow::Error, bool)> {
        let pending: Arc<Mutex<HashMap<u64, oneshot::Sender<JsonRpcResponse>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let closed = Arc::new(AtomicBool::new(false));
        let (writer_tx, writer_rx) = mpsc::channel::<String>(32);
        let connection = super::remote::start(
            name,
            config,
            transport,
            writer_rx,
            Arc::clone(&pending),
            Arc::clone(&closed),
        )
        .await
        .map_err(|err| (err, false))?;

        let handle = McpHandle::new(name, config, pending, closed, writer_tx);
        let mut client = Self {
            handle,
            backend: Backend::Remote(connection),
            #[cfg(unix)]
            relay: None,
        };

        if let Err(err) = client.initialize().await {
            let wants_sse = matches!(&client.backend, Backend::Remote(c) if c.wants_sse_fallback());
            return Err((
                err.context(format!("MCP server '{name}' failed to initialize")),
                wants_sse,
            ));
        }
        client
            .handle
            .refresh_tools()
            .await
            .with_context(|| format!("MCP server '{name}' failed to list tools"))
            .map_err(|err| (err, false))?;

        crate::logging::info(&format!(
            "MCP: Connected to '{}' with {} tools",
            name,
            client.handle.tools().len()
        ));
        Ok(client)
    }

    /// Get a shareable handle to this client
    pub fn handle(&self) -> McpHandle {
        self.handle.clone()
    }

    /// Initialize the MCP connection
    async fn initialize(&mut self) -> Result<()> {
        // Remote servers get the newest revision we speak; older servers
        // answer with the version they support, which is fine because jcode
        // only uses methods common to every revision.
        let protocol_version = match &self.backend {
            Backend::Stdio(_) => "2024-11-05",
            #[cfg(unix)]
            Backend::Peer(_) => anyhow::bail!("Shared MCP transport is already initialized"),
            Backend::Remote(connection) if connection.is_legacy() => "2024-11-05",
            Backend::Remote(_) => "2025-06-18",
        };
        let params = InitializeParams {
            protocol_version: protocol_version.to_string(),
            capabilities: ClientCapabilities::default(),
            client_info: ClientInfo {
                name: "jcode".to_string(),
                version: jcode_build_meta::pkg_version().to_string(),
            },
        };

        let response = self
            .handle
            .request("initialize", Some(serde_json::to_value(params)?))
            .await?;

        {
            let result = response
                .result
                .context("MCP initialize response has no result")?;
            let init_result: InitializeResult = serde_json::from_value(result)?;
            if let Backend::Remote(connection) = &self.backend {
                if !matches!(
                    init_result.protocol_version.as_str(),
                    "2024-11-05" | "2025-03-26" | "2025-06-18"
                ) {
                    anyhow::bail!(
                        "MCP server negotiated unsupported protocol version: {}",
                        init_result.protocol_version
                    );
                }
                connection.set_protocol_version(&init_result.protocol_version);
            }
            *self
                .handle
                .server_info
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner()) = init_result.server_info;
            *self
                .handle
                .instructions
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner()) = init_result
                .instructions
                .filter(|text| !text.trim().is_empty())
                .map(|text| match text.char_indices().nth(16_384) {
                    Some((end, _)) => format!("{}…", &text[..end]),
                    None => text,
                });
            *self
                .handle
                .capabilities
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner()) = init_result.capabilities;
        }

        // Send initialized notification
        let notif = JsonRpcNotification::new("notifications/initialized", None);
        let msg = serde_json::to_string(&notif)? + "\n";
        self.handle.writer_tx.send(msg).await?;

        Ok(())
    }

    /// Check if server is still running
    pub fn is_running(&mut self) -> bool {
        match &mut self.backend {
            Backend::Stdio(child) => matches!(child.try_wait(), Ok(None)),
            #[cfg(unix)]
            Backend::Peer(_) => !self.handle.is_closed(),
            Backend::Remote(connection) => connection.is_running(),
        }
    }

    /// Whether this client talks to a remote server.
    pub fn is_remote(&self) -> bool {
        matches!(self.backend, Backend::Remote(_))
    }

    /// Shutdown the server
    pub async fn shutdown(&mut self) {
        #[cfg(unix)]
        self.relay.take();
        match &mut self.backend {
            #[cfg(unix)]
            Backend::Peer(writer) => writer.abort(),
            Backend::Stdio(child) => {
                let _ = self
                    .handle
                    .writer_tx
                    .send("{\"jsonrpc\":\"2.0\",\"method\":\"shutdown\"}\n".to_string())
                    .await;

                tokio::time::sleep(std::time::Duration::from_millis(100)).await;

                kill_process_group(child);
                let _ = child.kill().await;
            }
            Backend::Remote(connection) => connection.shutdown().await,
        }
    }

    // === Legacy compatibility methods that delegate to handle ===

    pub fn name(&self) -> &str {
        &self.handle.name
    }

    pub fn server_info(&self) -> Option<ServerInfo> {
        self.handle.server_info()
    }

    pub fn tools(&self) -> Vec<McpToolDef> {
        self.handle.tools()
    }

    pub async fn call_tool(&self, name: &str, arguments: Value) -> Result<ToolCallResult> {
        self.handle.call_tool(name, arguments).await
    }

    pub async fn refresh_tools(&self) -> Result<()> {
        self.handle.refresh_tools().await
    }
}

impl Drop for McpClient {
    fn drop(&mut self) {
        #[cfg(unix)]
        if let Backend::Peer(writer) = &self.backend {
            writer.abort();
        }
        if let Backend::Stdio(child) = &mut self.backend {
            kill_process_group(child);
            if let Err(error) = child.start_kill() {
                crate::logging::info(&format!("MCP child cleanup failed: {error}"));
            }
        }
    }
}

fn kill_process_group(child: &Child) {
    #[cfg(unix)]
    if let Some(pid) = child.id() {
        // SAFETY: the child leads its own process group (process_group(0)).
        if let Err(error) = jcode_sys::kill(-(pid as i32), libc::SIGKILL)
            && error.raw_os_error() != Some(libc::ESRCH)
        {
            crate::logging::warn(&format!("Cannot terminate MCP process group: {error}"));
        }
    }
    #[cfg(not(unix))]
    let _ = child;
}

#[cfg(all(test, unix))]
#[path = "process_isolation_tests.rs"]
mod process_isolation_tests;

#[cfg(all(test, unix))]
#[path = "client_unit_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "channel_project_tests.rs"]
mod channel_project_tests;

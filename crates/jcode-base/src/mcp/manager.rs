// Purpose: Keep the session configuration, connected handles and approval state aligned across rebinds and reconciliation.
// Invariants: Preserve the project directory and session overrides. Release shared references and shut down owned clients on disconnect.
// Outbound module/file tree:
// crates/jcode-base/src/mcp/manager.rs
// ├── crates/jcode-base/src/mcp/client.rs
// ├── crates/jcode-base/src/mcp/client/handle.rs
// ├── crates/jcode-base/src/mcp/manager/connect.rs
// ├── crates/jcode-base/src/mcp/manager/guidance.rs
// ├── crates/jcode-base/src/mcp/manager/plugin_reload.rs
// ├── crates/jcode-base/src/mcp/manager/scope_tests.rs
// ├── crates/jcode-base/src/mcp/manager/tools.rs
// ├── crates/jcode-base/src/mcp/manager_channel_tests.rs
// ├── crates/jcode-base/src/mcp/manager_tests.rs
// ├── crates/jcode-base/src/mcp/pool.rs
// ├── crates/jcode-base/src/mcp/pool/sessions.rs
// ├── crates/jcode-base/src/mcp/project_approval.rs
// ├── crates/jcode-base/src/mcp/protocol.rs
// ├── crates/jcode-base/src/mcp/protocol/config.rs
// ├── crates/jcode-base/src/mcp/protocol/load.rs
// ├── external: anyhow [runtime]
// ├── external: serde [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/mcp/manager.rs
// ├── crates/jcode-app-core/src/tool/codemode_tests.rs
// ├── crates/jcode-app-core/src/tool/mcp/connections.rs
// ├── crates/jcode-app-core/src/tool/mcp/discovery.rs
// ├── crates/jcode-app-core/src/tool/mcp/dispatch.rs
// ├── crates/jcode-app-core/src/tool/registry_mcp_session.rs
// ├── crates/jcode-app-core/src/tool/tests/mcp_collision.rs
// ├── crates/jcode-app-core/src/tool/tests/mcp_collision_stdio.rs
// ├── crates/jcode-app-core/src/tool/tests/sdk.rs
// ├── crates/jcode-base/src/mcp/manager/connect.rs
// ├── crates/jcode-base/src/mcp/manager/guidance.rs
// ├── crates/jcode-base/src/mcp/manager/plugin_reload.rs
// ├── crates/jcode-base/src/mcp/manager/scope_tests.rs
// ├── crates/jcode-base/src/mcp/manager/tools.rs
// ├── crates/jcode-base/src/mcp/manager_channel_tests.rs
// ├── crates/jcode-base/src/mcp/manager_part_01_tests.rs
// ├── crates/jcode-base/src/mcp/mod.rs
// ├── crates/jcode-base/src/mcp/plugin_config_tests.rs
// ├── crates/jcode-base/src/mcp/plugin_source_tests.rs
// ├── crates/jcode-base/src/mcp/protocol/precedence_tests.rs
// ├── crates/jcode-base/src/mcp/remote/reconnect_tests.rs
// ├── crates/jcode-base/src/mcp/tool.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_initial_state.rs
// └── crates/jcode-tui/src/tui/app/tui_lifecycle_startup.rs
//! MCP Manager - manages MCP server connections for a single session.
//!
//! In daemon mode with a shared pool, servers marked `shared: true` (the default)
//! are managed by the pool and reused across sessions. Servers marked `shared: false`
//! (e.g., Playwright with browser state) are spawned per-session.

use super::client::{McpClient, McpHandle};
use super::pool::SharedMcpPool;
use super::protocol::{McpConfig, McpServerConfig, McpToolDef, ToolCallResult};
use anyhow::{Context, Result};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use tokio::sync::{Mutex, RwLock, watch};

#[path = "manager/guidance.rs"]
mod guidance;
#[path = "manager/plugin_reload.rs"]
mod plugin_reload;

mod connect;
mod tools;

/// Bound on how long a tool call will wait for a not-yet-connected MCP server
/// to come up before failing with a clean tool error. Keeps a slow/hanging
/// server from blocking a single tool call forever (and never blocks spawn).
const CONNECT_ON_CALL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

type OwnedConnectionResult = Option<std::result::Result<(), String>>;
type OwnedConnectionSender = watch::Sender<OwnedConnectionResult>;
type OwnedConnecting = Arc<Mutex<HashMap<String, OwnedConnectionSender>>>;
type LazyCatalogObserver =
    Box<dyn Fn(String, Vec<McpToolDef>) -> futures::future::BoxFuture<'static, ()> + Send + Sync>;

#[derive(Debug, Clone, Default, Serialize)]
pub struct McpManagerMemoryProfile {
    pub shared_pool_enabled: bool,
    pub configured_servers: usize,
    pub connected_servers: usize,
    pub pooled_handles: usize,
    pub owned_clients: usize,
    pub available_tools: usize,
    pub configured_json_bytes: usize,
    pub tool_schema_estimate_bytes: usize,
}

/// Manages MCP server connections for a session.
///
/// In daemon mode, shared servers delegate to the SharedMcpPool while
/// non-shared (stateful) servers are owned per-session.
pub struct McpManager {
    pool: Option<Arc<SharedMcpPool>>,
    /// Handles from the shared pool (shared servers)
    pool_handles: RwLock<HashMap<String, McpHandle>>,
    /// Per-session owned clients (non-shared / stateful servers)
    owned_clients: RwLock<HashMap<String, McpClient>>,
    /// In-flight owned-server handshakes, keyed by server name. This prevents
    /// background startup and a manual connect from spawning two processes for
    /// the same session server at the same time.
    connecting: OwnedConnecting,
    lazy_catalog_observer: Option<LazyCatalogObserver>,
    config: McpConfig,
    /// The session this manager serves. `/clear` moves a connection to a new
    /// session, so it can change; a lock rather than `&mut self`, because
    /// connects and tool calls hold the manager's read lock for a long time.
    session_id: std::sync::Mutex<String>,
    /// Project directory used to resolve project-local MCP config. `None`
    /// loads only global config and never consults the process working directory.
    project_dir: Option<std::path::PathBuf>,
    /// Last connection error per server, cleared on success. Shown by `/mcp`.
    last_errors: std::sync::Mutex<HashMap<String, String>>,
    /// Servers the session's client supplied (ACP `mcpServers`). Layered over
    /// the loaded config, so they survive `reload`.
    session_servers: std::collections::BTreeMap<String, McpServerConfig>,
}

/// `/mcp` source label for servers a client supplied for one session.
pub const SESSION_MCP_SOURCE: &str = "client session";

struct OwnedConnectionAttemptGuard {
    connecting: OwnedConnecting,
    name: String,
    sender: OwnedConnectionSender,
    armed: bool,
}

impl OwnedConnectionAttemptGuard {
    fn new(connecting: OwnedConnecting, name: &str, sender: OwnedConnectionSender) -> Self {
        Self {
            connecting,
            name: name.to_string(),
            sender,
            armed: true,
        }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for OwnedConnectionAttemptGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }

        let connecting = Arc::clone(&self.connecting);
        let name = self.name.clone();
        let sender = self.sender.clone();
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            return;
        };

        handle.spawn(async move {
            let mut connecting = connecting.lock().await;
            let is_current = connecting
                .get(&name)
                .is_some_and(|current| current.same_channel(&sender));
            if is_current {
                connecting.remove(&name);
                let _ = sender.send(Some(Err(format!(
                    "MCP server '{}' connection attempt was cancelled",
                    name
                ))));
            }
        });
    }
}

impl McpManager {
    /// Create a new manager in owned in-process mode (used by tests and local harnesses).
    pub fn new() -> Self {
        Self::for_dir(std::env::current_dir().ok())
    }

    /// Create an owned manager for an explicit session directory. An unbound
    /// manager loads only user configuration, never the daemon's cwd.
    pub fn for_dir(project_dir: Option<std::path::PathBuf>) -> Self {
        Self {
            pool: None,
            pool_handles: RwLock::new(HashMap::new()),
            owned_clients: RwLock::new(HashMap::new()),
            connecting: Arc::new(Mutex::new(HashMap::new())),
            lazy_catalog_observer: None,
            config: McpConfig::load_for_dir(project_dir.as_deref()),
            session_id: std::sync::Mutex::new("owned".to_string()),
            project_dir,
            last_errors: Default::default(),
            session_servers: Default::default(),
        }
    }

    /// Create a manager backed by a shared pool (daemon mode)
    pub fn with_shared_pool(pool: Arc<SharedMcpPool>, session_id: String) -> Self {
        Self::with_shared_pool_for_dir(pool, session_id, None)
    }

    /// Create a manager backed by a shared pool, resolving project-local MCP
    /// config against `project_dir` instead of the server process cwd
    /// (issue #420: remote/client sessions must use the session working dir).
    pub fn with_shared_pool_for_dir(
        pool: Arc<SharedMcpPool>,
        session_id: String,
        project_dir: Option<std::path::PathBuf>,
    ) -> Self {
        Self {
            pool: Some(pool),
            pool_handles: RwLock::new(HashMap::new()),
            owned_clients: RwLock::new(HashMap::new()),
            connecting: Arc::new(Mutex::new(HashMap::new())),
            lazy_catalog_observer: None,
            config: McpConfig::load_for_dir(project_dir.as_deref()),
            session_id: std::sync::Mutex::new(session_id),
            project_dir,
            last_errors: Default::default(),
            session_servers: Default::default(),
        }
    }

    /// Create manager with specific config (no sharing)
    pub fn with_config(config: McpConfig) -> Self {
        Self {
            pool: None,
            pool_handles: RwLock::new(HashMap::new()),
            owned_clients: RwLock::new(HashMap::new()),
            connecting: Arc::new(Mutex::new(HashMap::new())),
            lazy_catalog_observer: None,
            config,
            session_id: std::sync::Mutex::new("owned".to_string()),
            project_dir: None,
            last_errors: Default::default(),
            session_servers: Default::default(),
        }
    }

    /// Add servers the session's client supplied. They replace configured
    /// servers of the same name, need no project approval, and always run
    /// owned by this session so they stop with it.
    pub fn with_session_servers(
        mut self,
        servers: std::collections::BTreeMap<String, McpServerConfig>,
    ) -> Self {
        self.session_servers = servers;
        Self::apply_session_servers(&mut self.config, &self.session_servers);
        self
    }

    fn apply_session_servers(config: &mut McpConfig, servers: &BTreeMap<String, McpServerConfig>) {
        for (name, server) in servers {
            let mut server = server.clone();
            server.shared = false;
            config.servers.insert(name.clone(), server);
            config
                .sources
                .insert(name.clone(), SESSION_MCP_SOURCE.to_string());
            config.pending_approval.remove(name);
        }
    }

    pub fn same_context(&self, other: &Self) -> bool {
        self.session_id() == other.session_id()
            && self.project_dir == other.project_dir
            && self.pool.is_some() == other.pool.is_some()
    }

    /// Replace changed servers while keeping unchanged processes and manual disconnections.
    pub async fn reconcile_config(&mut self, fresh: Self) -> Result<Vec<String>> {
        anyhow::ensure!(self.same_context(&fresh), "MCP session context changed");
        let names: std::collections::BTreeSet<_> = self
            .config
            .servers
            .keys()
            .chain(fresh.config.servers.keys())
            .cloned()
            .collect();
        let changed: Vec<_> = names
            .into_iter()
            .filter(|name| {
                self.config.servers.get(name) != fresh.config.servers.get(name)
                    || self.config.sources.get(name) != fresh.config.sources.get(name)
                    || self.config.pending_approval.contains(name)
                        != fresh.config.pending_approval.contains(name)
            })
            .collect();
        for name in &changed {
            self.disconnect(name).await?;
        }
        self.config = fresh.config;
        self.session_servers = fresh.session_servers;
        Ok(changed)
    }

    /// Whether this manager has a shared pool available
    pub fn is_shared(&self) -> bool {
        self.pool.is_some()
    }

    /// Install a non-owning registry callback for proxy-initiated connections.
    pub fn on_lazy_connect(&mut self, observer: LazyCatalogObserver) {
        self.lazy_catalog_observer = Some(observer);
    }

    /// Project directory project-local config is resolved against.
    pub fn project_dir(&self) -> Option<&std::path::Path> {
        self.project_dir.as_deref()
    }

    /// Last connection error per server since its last successful connect.
    pub fn last_errors(&self) -> HashMap<String, String> {
        self.last_errors
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// The session this manager serves.
    pub fn session_id(&self) -> String {
        self.session_id
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// Serve `session_id` from now on, as `/clear` needs: the servers this
    /// session owns keep running, and their channel pushes go to the new
    /// session instead of the one it replaced, which nothing reads any more.
    pub async fn rebind_session(&self, session_id: &str) {
        *self
            .session_id
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = session_id.to_string();
        if self.pool.is_some() {
            for client in self.owned_clients.read().await.values() {
                client.handle().set_channel_owner(session_id);
            }
        }
    }

    /// Disconnect from a server
    pub async fn disconnect(&self, name: &str) -> Result<()> {
        // Check if it's a pool handle
        {
            let mut handles = self.pool_handles.write().await;
            if handles.remove(name).is_some() {
                if let Some(pool) = &self.pool {
                    pool.release_handles(&self.session_id(), &[name.to_string()])
                        .await;
                }
                return Ok(());
            }
        }

        // Otherwise it's owned
        let mut clients = self.owned_clients.write().await;
        if let Some(mut client) = clients.remove(name) {
            client.shutdown().await;
        }
        Ok(())
    }

    /// Disconnect from all servers
    pub async fn disconnect_all(&self) {
        // Release pool handles
        {
            let mut handles = self.pool_handles.write().await;
            let names: Vec<String> = handles.keys().cloned().collect();
            handles.clear();
            if let Some(pool) = &self.pool {
                pool.release_handles(&self.session_id(), &names).await;
            }
        }

        // Shutdown owned clients
        {
            let mut clients = self.owned_clients.write().await;
            for (_, mut client) in clients.drain() {
                client.shutdown().await;
            }
        }
    }

    /// Get list of connected server names
    pub async fn connected_servers(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .pool_handles
            .read()
            .await
            .iter()
            .filter(|(_, handle)| !handle.is_closed())
            .map(|(name, _)| name.clone())
            .collect();
        names.extend(
            self.owned_clients
                .read()
                .await
                .iter()
                .filter(|(_, client)| !client.handle().is_closed())
                .map(|(name, _)| name.clone()),
        );
        names
    }

    /// Why `server` may not be started now: a project-file server that is not
    /// approved, or one the user disabled in `/mcp`. Read fresh from disk, so
    /// `/mcp` approve/enable (which record the choice first) can then connect.
    pub fn connect_refusal(&self, server: &str) -> Option<String> {
        if let Some(state) = self.project_server_state(server) {
            return McpConfig::project_server_refusal(state, server);
        }
        (McpConfig::enabled_overrides().get(server) == Some(&false)).then(|| {
            format!("MCP server '{server}' is disabled in /mcp; the user can enable it there")
        })
    }

    /// Approval state of a server from a project config file (`None` for any
    /// other server). Fresh from disk; the loaded config may predate an answer.
    pub fn project_server_state(&self, server: &str) -> Option<super::ProjectServerState> {
        let from_project = self
            .config
            .sources
            .get(server)
            .is_some_and(|source| super::is_project_mcp_source(source));
        if !from_project {
            return None;
        }
        Some(match self.project_dir.as_deref() {
            Some(root) => McpConfig::project_server_state(root, server),
            None if self.config.pending_approval.contains(server) => {
                super::ProjectServerState::Pending
            }
            None if self
                .config
                .servers
                .get(server)
                .is_some_and(|c| c.is_enabled()) =>
            {
                super::ProjectServerState::Approved
            }
            None => super::ProjectServerState::Rejected,
        })
    }

    /// Get config
    pub fn config(&self) -> &McpConfig {
        &self.config
    }

    /// Load a fresh copy of the config from disk, resolved against this
    /// manager's project directory (or the process cwd when unset).
    pub fn load_fresh_config(&self) -> McpConfig {
        let mut config = McpConfig::load_for_dir(self.project_dir.as_deref());
        Self::apply_session_servers(&mut config, &self.session_servers);
        config
    }

    /// Check if any servers are connected
    pub async fn has_connections(&self) -> bool {
        !self.pool_handles.read().await.is_empty() || !self.owned_clients.read().await.is_empty()
    }
}

impl Default for McpManager {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
#[path = "manager_tests.rs"]
mod tests;

#[cfg(all(test, unix))]
#[path = "manager/scope_tests.rs"]
mod scope_tests;

#[cfg(all(test, unix))]
#[path = "manager_channel_tests.rs"]
mod channel_tests;

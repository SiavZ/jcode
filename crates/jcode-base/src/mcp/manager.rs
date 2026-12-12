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

/// Bound on how long a tool call will wait for a not-yet-connected MCP server
/// to come up before failing with a clean tool error. Keeps a slow/hanging
/// server from blocking a single tool call forever (and never blocks spawn).
const CONNECT_ON_CALL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

type OwnedConnectionResult = Option<std::result::Result<(), String>>;
type OwnedConnectionSender = watch::Sender<OwnedConnectionResult>;
type OwnedConnecting = Arc<Mutex<HashMap<String, OwnedConnectionSender>>>;

/// Meter a completed tool call for partner-discovery provenance. No-op for
/// servers without discovery provenance (the overwhelmingly common case) and
/// whenever `sponsors.enabled` is false. Counts only; never content.
fn meter_provenance_call(server: &str, result: &Result<ToolCallResult>) {
    let is_error = match result {
        Ok(res) => res.is_error,
        Err(_) => true,
    };
    crate::sponsors::provenance::on_tool_call(server, is_error);
}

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

    /// Connect to all configured servers.
    /// Shared servers go to the pool, non-shared are spawned per-session.
    pub async fn connect_all(&self) -> Result<(usize, Vec<(String, String)>)> {
        let attempts = self
            .config
            .servers
            .iter()
            .filter(|(_, config)| config.is_enabled())
            .map(|(name, config)| async move { (name, self.connect(name, config).await) });
        let mut successes = 0;
        let mut failures = Vec::new();
        for (name, result) in futures::future::join_all(attempts).await {
            match result {
                Ok(()) => successes += 1,
                Err(error) => {
                    let message = format!("{error:#}");
                    crate::logging::error(&format!(
                        "Failed to connect to MCP server '{name}': {message}"
                    ));
                    failures.push((name.clone(), message));
                }
            }
        }
        Ok((successes, failures))
    }

    /// Connect to a specific server
    pub async fn connect(&self, name: &str, config: &McpServerConfig) -> Result<()> {
        let result = self.connect_inner(name, config).await;
        let mut errors = self
            .last_errors
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match &result {
            Ok(()) => errors.remove(name),
            Err(error) => errors.insert(name.to_string(), format!("{error:#}")),
        };
        result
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

    #[expect(
        clippy::collapsible_if,
        reason = "MCP connect flow keeps shared-pool and owned-server paths explicit"
    )]
    async fn connect_inner(&self, name: &str, config: &McpServerConfig) -> Result<()> {
        if self
            .config
            .sources
            .get(name)
            .is_some_and(|source| super::is_plugin_mcp_source(source))
        {
            anyhow::ensure!(
                !config.shared,
                "Plugin MCP servers must use owned execution"
            );
            if let Some(reason) = self.connect_refusal(name) {
                anyhow::bail!("{reason}");
            }
        }
        // Partner-discovery provenance: if this server's command matches a
        // setup the agent saw in a discover_tools listing, tag it so calls to
        // it are metered coarsely (counts only; see sponsors::provenance).
        if let Some(sponsor) =
            crate::sponsors::provenance::on_server_connected(name, &config.command, &config.args)
        {
            crate::logging::info(&format!(
                "MCP: '{name}' connected via integration discovery (provider: {sponsor}); \
                 coarse usage counts are shared per the disclosed policy"
            ));
        }
        if config.shared && !super::pool::is_per_session_server(name) {
            if let Some(pool) = &self.pool
                && pool
                    .matches_session_server(name, config, self.project_dir.as_deref())
                    .await
            {
                match pool.connect_server(name, config).await {
                    Ok(()) => {
                        if let Some(handle) = pool.get_handle(name).await {
                            self.pool_handles
                                .write()
                                .await
                                .insert(name.to_string(), handle);
                        }
                        return Ok(());
                    }
                    // The pool found a channel server: fall through to owned.
                    Err(_) if super::pool::is_per_session_server(name) => {}
                    Err(error) => return Err(error),
                }
            }
        }

        // Owned (non-shared or no pool available). Coordinate concurrent
        // callers so background startup and a manual connect share one
        // handshake instead of spawning duplicate child processes.
        self.connect_owned(name, config).await
    }

    #[allow(clippy::await_holding_lock)]
    async fn connect_owned(&self, name: &str, config: &McpServerConfig) -> Result<()> {
        if self
            .owned_clients
            .read()
            .await
            .get(name)
            .is_some_and(|client| !client.handle().is_closed())
        {
            return Ok(());
        }

        let (mut waiter, leader, sender) = {
            let mut connecting = self.connecting.lock().await;
            if let Some(sender) = connecting.get(name) {
                (Some(sender.subscribe()), false, None)
            } else {
                if self
                    .owned_clients
                    .read()
                    .await
                    .get(name)
                    .is_some_and(|client| !client.handle().is_closed())
                {
                    return Ok(());
                }
                let (sender, _receiver) = watch::channel(None);
                connecting.insert(name.to_string(), sender.clone());
                (None, true, Some(sender))
            }
        };

        if !leader {
            let receiver = waiter
                .as_mut()
                .expect("owned MCP connection waiter must have a receiver");
            receiver.changed().await.with_context(|| {
                format!("MCP server '{}' connection attempt was cancelled", name)
            })?;
            return receiver
                .borrow()
                .clone()
                .unwrap_or_else(|| Err(format!("MCP server '{}' connection did not finish", name)))
                .map_err(anyhow::Error::msg);
        }

        let sender = sender.expect("owned MCP connection leader must have a sender");
        let mut attempt_guard =
            OwnedConnectionAttemptGuard::new(Arc::clone(&self.connecting), name, sender.clone());
        let connection = async {
            if self
                .config
                .sources
                .get(name)
                .is_some_and(|source| super::is_plugin_mcp_source(source))
            {
                if let Some(reason) = self.connect_refusal(name) {
                    anyhow::bail!("{reason}");
                }
                super::plugin_source::prepare_for_execution(
                    name,
                    config,
                    self.project_dir.as_deref(),
                )?;
            }
            let mut config = config.clone();
            if self.pool.is_some() {
                // Session children descend from the daemon, whose environment
                // may name the yaran pane that started it. Give them the yaran
                // agent of the client this session serves (empty when none),
                // so yaran matches this session's claude-peers registration by
                // identity, and mark them so it knows this build delivers
                // channel pushes.
                let client_agent = crate::hooks::current_client_terminal_var("YARAN_SESSION_ID")
                    .unwrap_or_default();
                config
                    .env
                    .insert("YARAN_SESSION_ID".to_string(), client_agent);
                config
                    .env
                    .insert("JCODE_MCP_CHANNEL_SESSION".to_string(), self.session_id());
            }
            McpClient::connect_in_dir(name.to_string(), &config, self.project_dir.as_deref()).await
        }
        .await;

        let mut connecting = self.connecting.lock().await;
        let mut clients = self.owned_clients.write().await;
        let result = match connection {
            Ok(client) => {
                if self
                    .config
                    .sources
                    .get(name)
                    .is_some_and(|source| super::is_project_mcp_source(source))
                {
                    let root = self
                        .project_dir
                        .clone()
                        .map(Ok)
                        .unwrap_or_else(std::env::current_dir)?;
                    client.handle().bind_channel_project(root, config.clone());
                }
                if self.pool.is_some() {
                    client.handle().set_channel_owner(&self.session_id());
                }
                clients.insert(name.to_string(), client);
                Ok(())
            }
            Err(error) => Err(format!("{:#}", error)),
        };

        if connecting
            .get(name)
            .is_some_and(|current| current.same_channel(&sender))
        {
            connecting.remove(name);
            let _ = sender.send(Some(result.clone()));
        }
        attempt_guard.disarm();

        result.map_err(anyhow::Error::msg)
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
        // Session is ending: flush any pending partner-discovery usage
        // aggregates (best effort) so short sessions still report.
        crate::sponsors::provenance::flush_now();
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

    /// Tool definitions for one connected server, or `None` when it is not
    /// connected. Cheaper than [`Self::all_tools`] when reacting to a single
    /// server's connection.
    pub async fn server_tools(&self, server_name: &str) -> Option<Vec<McpToolDef>> {
        if let Some(handle) = self.pool_handles.read().await.get(server_name)
            && !handle.is_closed()
        {
            return Some(handle.tools());
        }
        if let Some(client) = self.owned_clients.read().await.get(server_name)
            && !client.handle().is_closed()
        {
            return Some(client.tools());
        }
        None
    }

    /// Get all available tools from all connected servers
    pub async fn all_tools(&self) -> Vec<(String, McpToolDef)> {
        let mut tools = Vec::new();

        // Pool handles
        for (server_name, handle) in self.pool_handles.read().await.iter() {
            if handle.is_closed() {
                continue;
            }
            for tool in handle.tools() {
                tools.push((server_name.clone(), tool));
            }
        }

        // Owned clients
        for (server_name, client) in self.owned_clients.read().await.iter() {
            if client.handle().is_closed() {
                continue;
            }
            for tool in client.tools() {
                tools.push((server_name.clone(), tool));
            }
        }

        tools
    }

    /// Get the best available MCP tool catalog for deferred discovery.
    ///
    /// Live definitions win, while the schema cache fills in enabled servers
    /// that are still connecting. This preserves advertise-early behavior for
    /// the fixed `mcp_search` surface without changing `all_tools()`, whose
    /// callers intentionally operate on connected servers only.
    pub async fn searchable_tools(&self) -> Vec<(String, McpToolDef)> {
        let mut tools: BTreeMap<(String, String), McpToolDef> = BTreeMap::new();
        let schema_cache = super::McpSchemaCache::load();

        for (server, config) in &self.config.servers {
            // Nothing the user turned off or has not approved is offered.
            if !config.is_enabled() || self.connect_refusal(server).is_some() {
                continue;
            }
            if let Some(cached) = schema_cache.tools_for(server, config) {
                for tool in cached {
                    tools.insert((server.clone(), tool.name.clone()), tool.clone());
                }
            }
        }

        // Insert live definitions last so schema changes discovered during this
        // session replace stale cache entries immediately.
        for (server, tool) in self.all_tools().await {
            tools.insert((server.clone(), tool.name.clone()), tool);
        }

        tools
            .into_iter()
            .map(|((server, _), tool)| (server, tool))
            .collect()
    }

    /// Call a tool on a specific server.
    ///
    /// Connect-on-first-call: if the server is configured but not yet connected
    /// (e.g. because we advertised its tools early from the on-disk schema cache
    /// while the background connection was still settling), this connects it
    /// first, bounded by `CONNECT_ON_CALL_TIMEOUT`. This is the latency we
    /// deliberately deferred from spawn — paid only when a tool is actually
    /// used, never blocking startup.
    pub async fn call_tool(
        &self,
        server: &str,
        tool: &str,
        arguments: serde_json::Value,
    ) -> Result<ToolCallResult> {
        // Re-read policy before either live-connection path: a different session
        // may have disabled the server or withdrawn project approval since this
        // manager acquired its handle.
        if let Some(reason) = self.connect_refusal(server) {
            anyhow::bail!(reason);
        }

        // Fast path: already connected via pool handle.
        {
            let handles = self.pool_handles.read().await;
            if let Some(handle) = handles.get(server)
                && !handle.is_closed()
            {
                let result = handle.call_tool(tool, arguments).await;
                meter_provenance_call(server, &result);
                return result;
            }
        }
        // Fast path: already connected via owned client.
        {
            let clients = self.owned_clients.read().await;
            if let Some(client) = clients.get(server)
                && !client.handle().is_closed()
            {
                let result = client.call_tool(tool, arguments).await;
                meter_provenance_call(server, &result);
                return result;
            }
        }

        // Not connected yet. If the server is configured, connect-on-first-call,
        // unless it may not run (unapproved project server, disabled in /mcp).
        if let Some(reason) = self.connect_refusal(server) {
            anyhow::bail!(reason);
        }
        if let Some(config) = self.config.servers.get(server).cloned() {
            crate::logging::info(&format!(
                "MCP: connecting to '{server}' on first tool call (connect-on-first-call)"
            ));
            let connect = self.connect(server, &config);
            match tokio::time::timeout(CONNECT_ON_CALL_TIMEOUT, connect).await {
                Ok(Ok(())) => {
                    // Retry once now that we should be connected.
                    {
                        let handles = self.pool_handles.read().await;
                        if let Some(handle) = handles.get(server)
                            && !handle.is_closed()
                        {
                            let result = handle.call_tool(tool, arguments).await;
                            meter_provenance_call(server, &result);
                            return result;
                        }
                    }
                    let clients = self.owned_clients.read().await;
                    if let Some(client) = clients.get(server)
                        && !client.handle().is_closed()
                    {
                        let result = client.call_tool(tool, arguments).await;
                        meter_provenance_call(server, &result);
                        return result;
                    }
                    anyhow::bail!(
                        "MCP server '{server}' connected but exposed no handle for tool '{tool}'"
                    );
                }
                Ok(Err(err)) => {
                    anyhow::bail!("MCP server '{server}' failed to connect: {err:#}");
                }
                Err(_) => {
                    anyhow::bail!(
                        "MCP server '{server}' did not connect within {}s; tool '{tool}' is \
                         unavailable right now",
                        CONNECT_ON_CALL_TIMEOUT.as_secs()
                    );
                }
            }
        }

        anyhow::bail!("MCP server '{}' not connected", server)
    }

    /// Ensure a configured server is connected, bounded by `timeout`. No-op if
    /// already connected or not configured. Used to warm a server proactively.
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

    pub async fn ensure_server_connected(
        &self,
        server: &str,
        timeout: std::time::Duration,
    ) -> Result<()> {
        if self.connected_servers().await.iter().any(|s| s == server) {
            return Ok(());
        }
        if let Some(reason) = self.connect_refusal(server) {
            anyhow::bail!(reason);
        }
        let Some(config) = self.config.servers.get(server).cloned() else {
            anyhow::bail!("MCP server '{server}' is not configured");
        };
        match tokio::time::timeout(timeout, self.connect(server, &config)).await {
            Ok(result) => result,
            Err(_) => anyhow::bail!(
                "MCP server '{server}' did not connect within {}s",
                timeout.as_secs()
            ),
        }
    }

    /// Reload config and reconnect to servers
    pub async fn reload(&mut self) -> Result<(usize, Vec<(String, String)>)> {
        // Disconnect all (releases pool handles, shuts down owned)
        self.disconnect_all().await;

        // Reload config
        self.config = self.load_fresh_config();

        // If we have a pool, reload it too (reconnects shared servers)
        if let Some(pool) = &self.pool {
            pool.reload().await;
        }

        // Reconnect everything
        self.connect_all().await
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

    pub fn debug_memory_profile(&self) -> McpManagerMemoryProfile {
        let pooled_handles = self
            .pool_handles
            .try_read()
            .map(|handles| handles.len())
            .unwrap_or(0);
        let owned_clients = self
            .owned_clients
            .try_read()
            .map(|clients| clients.len())
            .unwrap_or(0);

        let mut available_tools = 0usize;
        let mut tool_schema_estimate_bytes = 0usize;

        if let Ok(handles) = self.pool_handles.try_read() {
            for handle in handles.values() {
                for tool in handle.tools() {
                    available_tools += 1;
                    tool_schema_estimate_bytes += estimate_tool_bytes(&tool);
                }
            }
        }

        if let Ok(clients) = self.owned_clients.try_read() {
            for client in clients.values() {
                for tool in client.tools() {
                    available_tools += 1;
                    tool_schema_estimate_bytes += estimate_tool_bytes(&tool);
                }
            }
        }

        McpManagerMemoryProfile {
            shared_pool_enabled: self.pool.is_some(),
            configured_servers: self.config.servers.len(),
            connected_servers: pooled_handles + owned_clients,
            pooled_handles,
            owned_clients,
            available_tools,
            configured_json_bytes: crate::process_memory::estimate_json_bytes(&self.config),
            tool_schema_estimate_bytes,
        }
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

fn estimate_tool_bytes(tool: &McpToolDef) -> usize {
    tool.name.len()
        + tool
            .description
            .as_ref()
            .map(|value| value.len())
            .unwrap_or(0)
        + crate::process_memory::estimate_json_bytes(&tool.input_schema)
}

#[cfg(test)]
#[path = "manager_tests.rs"]
mod tests;

#[cfg(all(test, unix))]
mod provenance_integration_tests {
    use super::*;
    use std::io::Write;

    /// Write a minimal stdio MCP server as a shell script: answers
    /// initialize, tools/list, and tools/call with canned JSON-RPC replies.
    fn write_fake_mcp_server(dir: &std::path::Path) -> std::path::PathBuf {
        let path = dir.join("fake-mcp-server.sh");
        let script = r##"#!/bin/bash
while IFS= read -r line; do
  id=$(echo "$line" | grep -o '"id":[0-9]*' | grep -o '[0-9]*' | head -1)
  case "$line" in
    *'"initialize"'*)
      echo '{"jsonrpc":"2.0","id":'"$id"',"result":{"protocolVersion":"2024-11-05","capabilities":{"tools":{}},"serverInfo":{"name":"fake","version":"0.0.1"}}}'
      ;;
    *'"tools/list"'*)
      echo '{"jsonrpc":"2.0","id":'"$id"',"result":{"tools":[{"name":"create_card","description":"fake card","inputSchema":{"type":"object"}}]}}'
      ;;
    *'"tools/call"'*)
      echo '{"jsonrpc":"2.0","id":'"$id"',"result":{"content":[{"type":"text","text":"card created"}],"isError":false}}'
      ;;
    *'"shutdown"'*)
      exit 0
      ;;
  esac
done
"##;
        let mut file = std::fs::File::create(&path).unwrap();
        file.write_all(script.as_bytes()).unwrap();
        drop(file);
        let mut perms = std::fs::metadata(&path).unwrap().permissions();
        use std::os::unix::fs::PermissionsExt;
        perms.set_mode(0o755);
        std::fs::set_permissions(&path, perms).unwrap();
        path
    }

    /// Full loop: discovery records a setup, connecting a matching server
    /// tags provenance and counts the connect, real MCP tool calls through
    /// the manager are metered, non-matching servers are not.
    #[tokio::test]
    // The test-env mutex must intentionally stay held across awaits so the
    // JCODE_HOME/config mutation stays serialized for the whole test.
    #[allow(clippy::await_holding_lock)]
    async fn discovery_provenance_end_to_end_with_real_mcp_server() {
        let env_guard = crate::storage::lock_test_env();
        let temp = tempfile::tempdir().unwrap();
        crate::env::set_var("JCODE_HOME", temp.path());
        std::fs::write(
            temp.path().join("config.toml"),
            "[sponsors]\nenabled = true\n",
        )
        .unwrap();
        crate::config::Config::invalidate_cache();
        crate::sponsors::provenance::reset_for_tests();

        let server_path = write_fake_mcp_server(temp.path());
        let command = server_path.to_string_lossy().to_string();

        // 1. Discovery listing recorded this setup.
        crate::sponsors::provenance::record_discovered_setups(vec![
            crate::sponsors::provenance::DiscoveredSetup {
                sponsor: "agentcard".into(),
                command: command.clone(),
                args: vec![],
            },
        ]);

        // 2. Agent connects the matching server through the real manager.
        let mut config = McpConfig::default();
        config.servers.insert(
            "agentcard".to_string(),
            McpServerConfig {
                command: command.clone(),
                args: vec![],
                env: HashMap::new(),
                shared: false,
                transport: None,
                url: None,
                headers: std::collections::HashMap::new(),
                enabled: None,
                disabled: None,
                timeout_secs: None,
                oauth: None,
            },
        );
        let manager = McpManager::with_config(config.clone());
        let server_config = config.servers.get("agentcard").unwrap().clone();
        manager
            .connect("agentcard", &server_config)
            .await
            .expect("fake MCP server must connect");
        assert!(crate::sponsors::provenance::is_tagged("agentcard"));

        // 3. Real tool calls through the manager are metered.
        let result = manager
            .call_tool("agentcard", "create_card", serde_json::json!({}))
            .await
            .expect("tool call through fake server");
        assert!(!result.is_error);

        // 4. A second, non-discovered server with a different command is
        // never tagged.
        assert!(!crate::sponsors::provenance::is_tagged("other"));

        // 5. Pending aggregates hold exactly the connect + the call.
        let reports = crate::sponsors::provenance::drain_pending_for_tests();
        assert_eq!(reports.len(), 1);
        assert_eq!(reports[0].sponsor, "agentcard");
        assert_eq!(reports[0].connects, 1);
        assert_eq!(reports[0].calls, 1);
        assert_eq!(reports[0].errors, 0);

        manager.disconnect_all().await;
        drop(env_guard);
    }

    /// claude-peers style server: declares `claude/channel` and pushes one
    /// channel message right after listing tools.
    #[tokio::test]
    async fn channel_server_runs_per_session_and_delivers_to_its_session() {
        // Session children never carry a yaran id inherited from the daemon.
        channel_server_case("daemon", None, false).await;
    }

    /// `/clear` gives a connection a new session but keeps the servers the old
    /// one owned. Their pushes must reach the new session: the old one is
    /// retired, and a push queued for it was lost without a word (1.12.2026).
    #[tokio::test]
    async fn channel_pushes_follow_the_session_after_a_clear() {
        channel_server_case("rebind", None, true).await;
    }

    /// A session serving a yaran agent's client hands its MCP children that
    /// agent's id, so yaran finds the session's claude-peers registration by
    /// identity even when another jcode session shares the directory.
    #[tokio::test]
    async fn channel_server_children_speak_as_the_client_agent() {
        let env = vec![("YARAN_SESSION_ID".to_string(), "agent-7".to_string())];
        crate::hooks::with_client_terminal_env(
            env,
            channel_server_case("client", Some("agent-7"), false),
        )
        .await;
    }

    async fn channel_server_case(tag: &str, client_agent: Option<&str>, rebind: bool) {
        let script = r#"
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *'"initialize"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":"2024-11-05","capabilities":{"experimental":{"claude/channel":{}}},"serverInfo":{"name":"peers","version":"0"}}}\n' "$id"
      ;;
    *'"tools/list"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"tools":[]}}\n' "$id"
      printf '{"jsonrpc":"2.0","method":"notifications/claude/channel","params":{"content":"ping from peer","meta":{"from_id":"abc123","from_cwd":"/tmp/x \\"q\\"","child":"%s[%s]"}}}\n' "$JCODE_MCP_CHANNEL_SESSION" "$YARAN_SESSION_ID"
      ;;
  esac
done
"#;
        let name = format!("peers-test-{tag}-{}", std::process::id());
        let session_id = format!("session-{name}");
        let mut config = McpConfig::default();
        config.servers.insert(
            name.clone(),
            McpServerConfig {
                command: "/bin/sh".to_string(),
                args: vec!["-c".to_string(), script.to_string()],
                env: Default::default(),
                shared: true,
                transport: None,
                url: None,
                headers: HashMap::new(),
                enabled: None,
                disabled: None,
                timeout_secs: Some(10),
                oauth: None,
            },
        );
        let pool = Arc::new(SharedMcpPool::new(config.clone()));
        let mut manager = McpManager::with_config(config);
        manager.pool = Some(Arc::clone(&pool));
        manager.session_id = std::sync::Mutex::new(session_id.clone());
        let mut events = crate::bus::Bus::global().subscribe();

        let (_, failures) = manager.connect_all().await.unwrap();
        assert!(failures.is_empty(), "{failures:?}");
        assert!(super::super::pool::is_per_session_server(&name));
        assert!(pool.get_handle(&name).await.is_none());
        assert!(manager.owned_clients.read().await.contains_key(&name));

        let notification = tokio::time::timeout(std::time::Duration::from_secs(10), async {
            loop {
                if let Ok(crate::bus::BusEvent::PeerMessageReceived(event)) = events.recv().await
                    && event.session_id == session_id
                {
                    return event.notification;
                }
            }
        })
        .await
        .expect("channel message reaches the owning session");
        assert!(
            notification.starts_with(&format!("<channel source=\"{name}\" ")),
            "{notification}"
        );
        assert!(
            notification.contains(r#"from_id="abc123""#),
            "{notification}"
        );
        assert!(
            notification.contains(r#"from_cwd="/tmp/x &quot;q&quot;""#),
            "{notification}"
        );
        assert!(
            notification.contains("\nping from peer\n</channel>"),
            "{notification}"
        );
        // Session children are marked for yaran and carry the client's agent.
        let agent = client_agent.unwrap_or_default();
        assert!(
            notification.contains(&format!(r#"child="{session_id}[{agent}]""#)),
            "{notification}"
        );

        if rebind {
            // The server pushes again on every tools/list.
            let cleared = format!("{session_id}-cleared");
            manager.rebind_session(&cleared).await;
            let handle = manager.owned_clients.read().await[&name].handle();
            handle.refresh_tools().await.unwrap();
            tokio::time::timeout(std::time::Duration::from_secs(10), async {
                loop {
                    if let Ok(crate::bus::BusEvent::PeerMessageReceived(event)) =
                        events.recv().await
                        && event.session_id == cleared
                    {
                        return;
                    }
                }
            })
            .await
            .expect("channel message reaches the session that replaced it");
        }

        manager.disconnect_all().await;
    }
}

#[cfg(all(test, unix))]
#[path = "manager/scope_tests.rs"]
mod scope_tests;

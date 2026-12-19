// Purpose: Connect enabled servers through a matching shared pool or coordinate one owned connection per name.
// Invariants: Revalidate plugin provenance and approval before preparing data. Bound warmup and wake waiters on cancellation.
// Outbound module/file tree:
// crates/jcode-base/src/mcp/manager/connect.rs
// ├── crates/jcode-base/src/hooks/context.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/mcp/client.rs
// ├── crates/jcode-base/src/mcp/client/handle.rs
// ├── crates/jcode-base/src/mcp/manager.rs
// ├── crates/jcode-base/src/mcp/plugin_source.rs
// ├── crates/jcode-base/src/mcp/pool.rs
// ├── crates/jcode-base/src/mcp/pool/sessions.rs
// ├── crates/jcode-base/src/mcp/protocol.rs
// ├── crates/jcode-base/src/mcp/protocol/config.rs
// ├── crates/jcode-base/src/mcp/protocol/load.rs
// ├── crates/jcode-base/src/plugin.rs
// ├── crates/jcode-base/src/plugin/activation.rs
// ├── crates/jcode-base/src/plugin/data.rs
// ├── external: anyhow [runtime]
// ├── external: futures [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/mcp/manager/connect.rs
// ├── crates/jcode-base/src/mcp/manager.rs
// ├── crates/jcode-base/src/mcp/manager/guidance.rs
// ├── crates/jcode-base/src/mcp/manager/plugin_reload.rs
// ├── crates/jcode-base/src/mcp/manager/scope_tests.rs
// ├── crates/jcode-base/src/mcp/manager/tools.rs
// ├── crates/jcode-base/src/mcp/manager_channel_tests.rs
// ├── crates/jcode-base/src/mcp/manager_part_01_tests.rs
// ├── crates/jcode-base/src/mcp/plugin_config_tests.rs
// └── crates/jcode-base/src/mcp/plugin_source_tests.rs
use super::*;
use crate::mcp::plugin_source::{PluginMcpSource, load_sources};
use std::path::Path;

impl McpManager {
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

    #[expect(
        clippy::collapsible_if,
        reason = "MCP connect flow keeps shared-pool and owned-server paths explicit"
    )]
    async fn connect_inner(&self, name: &str, config: &McpServerConfig) -> Result<()> {
        if self
            .config
            .sources
            .get(name)
            .is_some_and(|source| crate::mcp::is_plugin_mcp_source(source))
        {
            anyhow::ensure!(
                !config.shared,
                "Plugin MCP servers must use owned execution"
            );
            if let Some(reason) = self.connect_refusal(name) {
                anyhow::bail!("{reason}");
            }
        }
        if config.shared && !crate::mcp::pool::is_per_session_server(name) {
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
                    Err(_) if crate::mcp::pool::is_per_session_server(name) => {}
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
                .is_some_and(|source| crate::mcp::is_plugin_mcp_source(source))
            {
                if let Some(reason) = self.connect_refusal(name) {
                    anyhow::bail!("{reason}");
                }
                prepare_for_execution(name, config, self.project_dir.as_deref())?;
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
                    .is_some_and(|source| crate::mcp::is_project_mcp_source(source))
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

    /// Ensure a configured server is connected, bounded by `timeout`. No-op if
    /// already connected or not configured. Used to warm a server proactively.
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
}

/// Resolve current enabled identity rather than trusting a config environment
/// variable. Discovery remains read-only; this is called only by child startup.
fn prepare_for_execution(
    name: &str,
    config: &McpServerConfig,
    project_dir: Option<&Path>,
) -> anyhow::Result<()> {
    let effective = McpConfig::load_for_dir(project_dir);
    let expected = effective.servers.get(name).ok_or_else(|| {
        anyhow::anyhow!("Plugin MCP source is no longer enabled; reload plugin sources")
    })?;
    anyhow::ensure!(
        effective
            .sources
            .get(name)
            .is_some_and(|source| crate::mcp::is_plugin_mcp_source(source)),
        "MCP source is no longer a plugin"
    );
    anyhow::ensure!(
        !effective.pending_approval.contains(name),
        "Plugin MCP source requires project approval"
    );
    anyhow::ensure!(
        serde_json::to_value(expected)? == serde_json::to_value(config)?,
        "Plugin MCP configuration changed; reload plugin sources before connecting"
    );
    let roots = match project_dir {
        Some(dir) => crate::plugin::enabled_plugins_for_dir(dir),
        None => crate::plugin::enabled_user_plugins(),
    };
    for plugin in roots {
        let source = PluginMcpSource {
            id: format!("{}@{}", plugin.name, plugin.marketplace),
            root: plugin.root.clone(),
            scope: plugin.scope,
            plugin: Some(plugin.clone()),
        };
        let discovered = load_sources([source]);
        if discovered.servers.contains_key(name)
            && discovered.sources.get(name) == effective.sources.get(name)
        {
            if !config.is_remote() {
                crate::plugin::prepare_data_dir(&plugin)?;
            }
            return Ok(());
        }
    }
    anyhow::bail!("Plugin MCP source is no longer enabled; reload plugin sources")
}

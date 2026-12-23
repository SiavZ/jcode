// Purpose: Register MCP tools without a directory override and rebind active connections after session replacement.
// Invariants: Use the current registration manager without holding the registration read guard during rebinding.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/registry_mcp_session.rs
// ├── crates/jcode-app-core/src/tool/plugin_mcp_refresh.rs
// ├── crates/jcode-app-core/src/tool/registry_handles.rs
// ├── crates/jcode-app-core/src/tool/registry_mcp.rs
// ├── crates/jcode-base/src/mcp/manager.rs
// ├── crates/jcode-base/src/mcp/pool.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/tool/registry_mcp_session.rs
// ├── crates/jcode-app-core/src/server/client_session/clear.rs
// └── crates/jcode-app-core/src/tool/mod.rs
use super::*;

impl Registry {
    /// Register MCP tools (MCP management and server tools)
    /// Connections happen in background to avoid blocking startup.
    /// If `event_tx` is provided, sends an McpStatus event when connections complete.
    /// If `shared_pool` is provided, shared servers reuse processes from the pool.
    pub async fn register_mcp_tools(
        &self,
        event_tx: Option<tokio::sync::mpsc::UnboundedSender<crate::protocol::ServerEvent>>,
        shared_pool: Option<std::sync::Arc<crate::mcp::SharedMcpPool>>,
        session_id: Option<String>,
    ) {
        self.register_mcp_tools_for_dir(event_tx, shared_pool, session_id, None)
            .await
    }

    /// Point this registry's MCP servers at the session `/clear` made. The
    /// servers keep running, and their channel pushes (claude-peers, amq) must
    /// reach the new session: the one it replaced is retired and never reads.
    pub async fn rebind_mcp_session(&self, session_id: &str) {
        let manager = self
            .plugin_mcp_refresh
            .read()
            .await
            .as_ref()
            .map(|state| std::sync::Arc::clone(&state.manager));
        if let Some(manager) = manager {
            manager.read().await.rebind_session(session_id).await;
        }
    }

    /// Give a test registry an MCP manager without loading the user's config,
    /// which would start their real servers.
    #[cfg(test)]
    pub(crate) async fn install_mcp_manager_for_test(
        &self,
        manager: std::sync::Arc<RwLock<crate::mcp::McpManager>>,
    ) {
        *self.plugin_mcp_refresh.write().await = Some(PluginMcpRefresh::new(manager));
    }
}

// Purpose: Report live and deferred tool counts and failed enabled servers after connection attempts.
// Invariants: Count only deferrable cached schemas and suppress events for retired management tools.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/registry_mcp/readiness.rs
// ├── crates/jcode-app-core/src/tool/registry_handles.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/mcp/mod.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-tool-core/src/lib.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
use super::*;

impl Registry {
    pub(super) async fn publish_mcp_ready(
        &self,
        event_tx: &Option<tokio::sync::mpsc::UnboundedSender<crate::protocol::ServerEvent>>,
        session_id: &Option<String>,
        manager: &Arc<tokio::sync::RwLock<crate::mcp::McpManager>>,
        expected: &Arc<dyn Tool>,
    ) {
        let (Some(tx), Some(session_id)) = (event_tx, session_id) else {
            return;
        };
        let manager = manager.read().await;
        let connected = manager.connected_servers().await;
        let cache = crate::mcp::McpSchemaCache::load();
        let mut tool_count = manager.all_tools().await.len();
        let mut failed_servers = Vec::new();
        for (name, config) in &manager.config().servers {
            if !config.is_enabled() || connected.contains(name) {
                continue;
            }
            // A deferred shared helper has not failed: its verified cached
            // catalog is advertised and it connects on first call.
            match cache
                .tools_for(name, config)
                .filter(|_| cache.can_defer(name, config))
            {
                Some(tools) => tool_count += tools.len(),
                None => failed_servers.push(name.clone()),
            }
        }
        failed_servers.sort();
        // A retired registration cannot announce readiness for its replacement.
        let tools = self.tools.read().await;
        if tools
            .get("mcp")
            .is_some_and(|current| Arc::ptr_eq(current, expected))
            && tx
                .send(crate::protocol::ServerEvent::McpReady {
                    session_id: session_id.clone(),
                    tool_count,
                    failed_servers,
                })
                .is_err()
        {
            crate::logging::debug("MCP readiness observer disconnected");
        }
    }
}

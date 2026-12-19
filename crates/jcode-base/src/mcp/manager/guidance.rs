// Purpose: Read instructions from an active pooled or owned MCP connection.
// Invariants: A closed handle cannot supply initialization guidance.
// Outbound module/file tree:
// crates/jcode-base/src/mcp/manager/guidance.rs
// ├── crates/jcode-base/src/mcp/client.rs
// ├── crates/jcode-base/src/mcp/client/handle.rs
// ├── crates/jcode-base/src/mcp/manager.rs
// ├── crates/jcode-base/src/mcp/manager/connect.rs
// ├── crates/jcode-base/src/mcp/pool.rs
// ├── crates/jcode-base/src/mcp/protocol.rs
// ├── crates/jcode-base/src/mcp/protocol/config.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

impl McpManager {
    pub async fn server_instructions(&self, server: &str) -> Option<String> {
        if let Some(handle) = self.pool_handles.read().await.get(server)
            && !handle.is_closed()
        {
            return handle.instructions();
        }
        self.owned_clients
            .read()
            .await
            .get(server)
            .filter(|client| !client.handle().is_closed())
            .and_then(|client| client.handle().instructions())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[tokio::test]
    async fn closed_servers_do_not_supply_instructions() {
        let server: McpServerConfig = serde_json::from_value(serde_json::json!({
            "command":"/bin/sh", "args":["-c",r#"
while IFS= read -r line; do
  case "$line" in
    *'"initialize"'*) echo '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2024-11-05","capabilities":{},"instructions":"Use workspace A"}}' ;;
    *'"tools/list"'*) echo '{"jsonrpc":"2.0","id":2,"result":{"tools":[]}}' ;;
    *'"fixture/exit"'*) exit 0 ;;
  esac
done
"#], "timeout_secs":5
        })).unwrap();
        for shared in [false, true] {
            let server = McpServerConfig {
                shared,
                ..server.clone()
            };
            let mut config = McpConfig::default();
            config.servers.insert("guidance".into(), server.clone());
            let mut manager = McpManager::with_config(config.clone());
            if shared {
                manager.pool = Some(Arc::new(SharedMcpPool::new(config)));
            }
            manager.connect("guidance", &server).await.unwrap();
            assert_eq!(
                manager.server_instructions("guidance").await.as_deref(),
                Some("Use workspace A")
            );
            let handle = if shared {
                manager.pool_handles.read().await["guidance"].clone()
            } else {
                manager.owned_clients.read().await["guidance"].handle()
            };
            handle.request("fixture/exit", None).await.unwrap_err();
            assert!(handle.is_closed());
            assert!(manager.server_instructions("guidance").await.is_none());
        }
    }
}

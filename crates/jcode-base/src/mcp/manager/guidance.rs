//! Purpose: Expose initialization guidance only while its MCP connection remains usable.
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
            let mut manager = McpManager::with_config(McpConfig::default());
            if shared {
                manager.pool = Some(Arc::new(SharedMcpPool::new(McpConfig::default())));
            }
            manager
                .connect(
                    "guidance",
                    &McpServerConfig {
                        shared,
                        ..server.clone()
                    },
                )
                .await
                .unwrap();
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

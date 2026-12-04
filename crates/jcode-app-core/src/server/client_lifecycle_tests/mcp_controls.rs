//! Purpose: Keep accepted MCP controls responsive and owned after the requester leaves.
#![cfg(unix)]
use super::session_metadata::{SocketClient, TestSessionEnv};
use super::system_prompt::SystemPromptSocketFixture;
use super::*;
use serde_json::json;

#[tokio::test]
async fn blocked_mcp_control_keeps_ping_responsive_and_commits_after_detach() {
    let _lock = crate::storage::lock_test_env();
    let home = IsolatedReloadRecoveryEnv::new();
    let _test = TestSessionEnv::new();
    let fixture = SystemPromptSocketFixture::new();
    let mut client = SocketClient::new(&fixture);
    client.subscribe(&home, None).await;
    let binding = client.inspect().await;
    let session_id = binding["target"]["session"].as_str().unwrap();
    let registry = fixture.sessions.tool_registry(session_id).unwrap();
    let config = serde_json::from_value(json!({"servers": {
        "owned-control": {"command":"unused", "enabled":false, "shared":false}
    }}))
    .unwrap();
    let manager = Arc::new(RwLock::new(crate::mcp::McpManager::with_config(config)));
    registry
        .register(
            "mcp".into(),
            Arc::new(
                crate::tool::mcp::McpManagementTool::new(Arc::clone(&manager))
                    .with_registry(registry.clone()),
            ),
        )
        .await;
    let blocked = manager.write().await;
    client.send_raw(json!({"type":"runtime_command", "id":901, "command":"mcp", "args":["disable","owned-control"]})).await;
    client.send_raw(json!({"type":"ping", "id":902})).await;
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if matches!(client.next_event().await, ServerEvent::Pong { id: 902, .. }) {
                break;
            }
        }
    })
    .await
    .expect("blocked MCP controls must leave the socket loop reading");
    client.close().await;
    drop(blocked);
    tokio::time::timeout(Duration::from_secs(3), async {
        while crate::mcp::McpConfig::enabled_overrides().get("owned-control") != Some(&false) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("accepted MCP control was cancelled by detach");
}

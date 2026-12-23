// Purpose: Hold MCP management work across a disconnect or a queued subscription on Unix.
// Invariants: Continue answering pings and let accepted registry changes finish after the requester leaves.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_lifecycle_tests/mcp_controls.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_part_01_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests/session_metadata.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests/system_prompt.rs
// ├── crates/jcode-app-core/src/tool/mcp.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/mcp/mod.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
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
        .install_mcp_manager_for_test(Arc::clone(&manager))
        .await;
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

#[tokio::test]
async fn subscription_queued_behind_live_mcp_control_keeps_ping_responsive() {
    let _lock = crate::storage::lock_test_env();
    let home = IsolatedReloadRecoveryEnv::new();
    let _test = TestSessionEnv::new();
    let started = home._home.path().join("mcp-started");
    let release = home._home.path().join("mcp-release");
    let script = home._home.path().join("blocked-mcp.sh");
    std::fs::write(&script, r#"
printf started > "$STARTED"
while [ ! -f "$RELEASE" ]; do sleep 0.01; done
while IFS= read -r line; do
  id=$(printf '%s\n' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *'"initialize"'*)
      echo '{"jsonrpc":"2.0","id":'"$id"',"result":{"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"fixture","version":"1"}}}' ;;
    *'"tools/list"'*)
      echo '{"jsonrpc":"2.0","id":'"$id"',"result":{"tools":[{"name":"echo","inputSchema":{"type":"object"}}]}}' ;;
  esac
done
"#).unwrap();
    std::fs::write(
        home._home.path().join("mcp.json"),
        json!({"servers":{"blocked":{
            "command":"sh", "args":[script], "enabled":false, "shared":false,
            "env":{"STARTED":started,"RELEASE":release}
        }}})
        .to_string(),
    )
    .unwrap();
    let fixture = SystemPromptSocketFixture::new();
    let mut client = SocketClient::new(&fixture);
    client.subscribe(&home, None).await;
    let binding = client.inspect().await;
    let session_id = binding["target"]["session"].as_str().unwrap().to_string();
    client.send_raw(json!({"type":"runtime_command", "id":911, "command":"mcp", "args":["enable","blocked"]})).await;
    tokio::time::timeout(Duration::from_secs(3), async {
        while !started.exists() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("direct MCP control must reach its blocked handshake");
    client
        .send_raw(json!({"type":"subscribe", "id":912,
        "working_dir":home._home.path(), "target_session_id":session_id,
        "continue_on_disconnect":true}))
        .await;
    client.send_raw(json!({"type":"ping", "id":913})).await;
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if matches!(client.next_event().await, ServerEvent::Pong { id: 913, .. }) {
                break;
            }
        }
    })
    .await
    .expect("subscription must defer its writer behind the live MCP action");
    std::fs::write(release, "release").unwrap();
    let registry = fixture.sessions.tool_registry(&session_id).unwrap();
    tokio::time::timeout(Duration::from_secs(3), async {
        while !registry
            .tool_names()
            .await
            .contains(&"mcp__blocked__echo".to_string())
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("accepted action and queued subscription must finish after release");
    client.close().await;
}

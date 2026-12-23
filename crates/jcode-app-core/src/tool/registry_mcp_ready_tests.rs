// Purpose: Exercise fresh, reused and replaced MCP registrations with an empty manager.
// Invariants: Expect readiness from the active registration and silence from its predecessor.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/registry_mcp_ready_tests.rs
// ├── crates/jcode-app-core/src/tool/mcp.rs
// ├── crates/jcode-app-core/src/tool/registry_builtins.rs
// ├── crates/jcode-app-core/src/tool/registry_catalog.rs
// ├── crates/jcode-app-core/src/tool/registry_handles.rs
// ├── crates/jcode-app-core/src/tool/registry_mcp.rs
// ├── crates/jcode-app-core/src/tool/registry_mcp/readiness.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/mcp/mod.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-tool-core/src/lib.rs
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn empty_and_reused_mcp_registration_publish_ready_but_retired_registration_cannot() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let registry = Registry::empty();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let session_id = "mcp-ready-current-registration".to_owned();
    for _ in 0..2 {
        registry
            .register_mcp_tools_for_dir(
                Some(tx.clone()),
                None,
                Some(session_id.clone()),
                Some(dir.path().to_owned()),
            )
            .await;
        tokio::time::timeout(std::time::Duration::from_secs(2), async {
            loop {
                if let Some(crate::protocol::ServerEvent::McpReady {
                    session_id: ready_session,
                    tool_count,
                    failed_servers,
                }) = rx.recv().await
                {
                    assert_eq!(ready_session, session_id);
                    assert_eq!(tool_count, 0);
                    assert!(failed_servers.is_empty());
                    break;
                }
            }
        })
        .await
        .expect("both fresh and reused registrations must become ready");
    }
    let expected = registry.tools.read().await.get("mcp").unwrap().clone();
    let manager = Arc::new(tokio::sync::RwLock::new(crate::mcp::McpManager::for_dir(
        Some(dir.path().to_owned()),
    )));
    let replacement: Arc<dyn Tool> = Arc::new(mcp::McpManagementTool::new(manager.clone()));
    registry.register("mcp".into(), replacement).await;
    registry
        .publish_mcp_ready(&Some(tx), &Some(session_id), &manager, &expected)
        .await;
    assert!(
        rx.try_recv().is_err(),
        "obsolete registration emitted readiness"
    );
}

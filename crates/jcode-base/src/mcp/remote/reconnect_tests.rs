// Purpose: Exercise owned and pooled managers after a remote session returns HTTP 404.
// Invariants: Fail the original call once and use a replacement connection only for subsequent calls.
// Outbound module/file tree:
// crates/jcode-base/src/mcp/remote/reconnect_tests.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/mcp/manager.rs
// ├── crates/jcode-base/src/mcp/manager/tools.rs
// ├── crates/jcode-base/src/mcp/pool.rs
// ├── crates/jcode-base/src/mcp/pool/sessions.rs
// ├── crates/jcode-base/src/mcp/project_approval.rs
// ├── crates/jcode-base/src/mcp/protocol/config.rs
// ├── crates/jcode-base/src/mcp/remote_tests.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: jcode_env [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn owned_manager_reconnects_only_on_next_call_after_session_404() {
    use crate::mcp::manager::McpManager;
    use crate::mcp::protocol::McpConfig;
    let fixture = Fixture::start(Plan::default()).await;
    let mut server = fixture.config("http");
    server.shared = false;
    let config = McpConfig {
        servers: HashMap::from([("reconnect".to_string(), server)]),

        ..Default::default()
    };
    let manager = McpManager::with_config(config);
    let error = manager
        .call_tool("reconnect", "expire", json!({"operation":"first"}))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("session expired"));
    assert!(manager.connected_servers().await.is_empty());
    assert!(manager.all_tools().await.is_empty());
    let (first, second) = tokio::join!(
        manager.call_tool("reconnect", "echo", json!({"operation":"second"})),
        manager.call_tool("reconnect", "echo", json!({"operation":"third"})),
    );
    assert_eq!(text(first.unwrap()), "{\"operation\":\"second\"}");
    assert_eq!(text(second.unwrap()), "{\"operation\":\"third\"}");
    assert_eq!(manager.connected_servers().await, vec!["reconnect"]);
    assert_eq!(
        fixture
            .requests()
            .iter()
            .filter(|r| r.body["method"] == "initialize")
            .count(),
        2
    );
    assert_eq!(
        fixture
            .requests()
            .iter()
            .filter(|r| r.body.pointer("/params/name") == Some(&json!("expire")))
            .count(),
        1
    );
    for request in fixture
        .requests()
        .iter()
        .filter(|r| r.body["method"] == "initialize")
    {
        assert!(!request.headers.contains_key(SESSION_HEADER));
    }
    manager.disconnect_all().await;
}

#[tokio::test]
async fn shared_manager_and_pool_replace_expired_handles_without_replaying_calls() {
    use crate::mcp::manager::McpManager;
    use crate::mcp::pool::SharedMcpPool;
    use crate::mcp::protocol::McpConfig;
    let _env_guard = crate::storage::lock_test_env();
    let fixture = Fixture::start(Plan::default()).await;
    let config = McpConfig {
        servers: HashMap::from([("reconnect".to_string(), fixture.config("http"))]),

        ..Default::default()
    };
    let project = tempfile::tempdir().unwrap();
    std::fs::write(
        project.path().join(".mcp.json"),
        serde_json::to_vec(&config).unwrap(),
    )
    .unwrap();
    // A project `.mcp.json` server needs approval before anything may start
    // it; record one in a throwaway jcode home.
    struct RestoreHome(Option<std::ffi::OsString>);
    impl Drop for RestoreHome {
        fn drop(&mut self) {
            match self.0.take() {
                Some(home) => crate::env::set_var("JCODE_HOME", home),
                None => crate::env::remove_var("JCODE_HOME"),
            }
        }
    }
    let home = tempfile::tempdir().unwrap();
    let _restore = RestoreHome(jcode_env::var_os("JCODE_HOME"));
    crate::env::set_var("JCODE_HOME", home.path());
    McpConfig::set_project_approval(
        project.path(),
        "reconnect",
        crate::mcp::McpApproval::Approve,
    )
    .unwrap();
    let pool = Arc::new(SharedMcpPool::new(config));
    let manager = McpManager::with_shared_pool_for_dir(
        Arc::clone(&pool),
        "one".into(),
        Some(project.path().to_path_buf()),
    );
    let other = McpManager::with_shared_pool_for_dir(
        Arc::clone(&pool),
        "two".into(),
        Some(project.path().to_path_buf()),
    );
    manager
        .call_tool("reconnect", "echo", json!({}))
        .await
        .unwrap();
    other
        .call_tool("reconnect", "echo", json!({}))
        .await
        .unwrap();
    let expired = pool.get_handle("reconnect").await.unwrap();
    let error = manager
        .call_tool("reconnect", "expire", json!({"operation":"first"}))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("session expired"));
    assert!(expired.is_closed());
    assert!(manager.connected_servers().await.is_empty());
    assert!(other.connected_servers().await.is_empty());
    assert!(pool.connected_servers().await.is_empty());
    assert!(pool.get_handle("reconnect").await.is_none());
    assert!(!pool.has_connections().await);
    let (first, second) = tokio::join!(
        manager.call_tool("reconnect", "echo", json!({"operation":"second"})),
        other.call_tool("reconnect", "echo", json!({"operation":"third"})),
    );
    assert_eq!(text(first.unwrap()), "{\"operation\":\"second\"}");
    assert_eq!(text(second.unwrap()), "{\"operation\":\"third\"}");
    assert!(pool.has_connections().await);
    assert_eq!(
        fixture
            .requests()
            .iter()
            .filter(|r| r.body["method"] == "initialize")
            .count(),
        2
    );
    assert_eq!(
        fixture
            .requests()
            .iter()
            .filter(|r| r.body.pointer("/params/name") == Some(&json!("expire")))
            .count(),
        1
    );
    manager.disconnect_all().await;
    other.disconnect_all().await;
    pool.disconnect_all().await;
}

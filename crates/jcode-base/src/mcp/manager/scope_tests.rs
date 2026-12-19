// Purpose: Compare project-local managers with the shared startup configuration and directory.
// Invariants: Identical stdio definitions in different bound directories cannot share a process.
// Outbound module/file tree:
// crates/jcode-base/src/mcp/manager/scope_tests.rs
// ├── crates/jcode-base/src/mcp/manager.rs
// ├── crates/jcode-base/src/mcp/manager/connect.rs
// ├── crates/jcode-base/src/mcp/pool.rs
// ├── crates/jcode-base/src/mcp/pool/sessions.rs
// ├── crates/jcode-base/src/mcp/protocol.rs
// ├── crates/jcode-base/src/mcp/protocol/config.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

fn configuration(root: &std::path::Path, tag: &str) -> McpConfig {
    std::os::unix::fs::symlink("/bin/sh", root.join("server")).unwrap();
    let script = format!(
        r#"
printf '%s|{tag}\n' "$PWD" >> "$STARTS"
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *'"initialize"'*) printf '{{"jsonrpc":"2.0","id":%s,"result":{{"protocolVersion":"2024-11-05","capabilities":{{}},"serverInfo":{{"name":"fixture","version":"0"}}}}}}\n' "$id" ;;
    *'"tools/list"'*) printf '{{"jsonrpc":"2.0","id":%s,"result":{{"tools":[]}}}}\n' "$id" ;;
  esac
done
"#
    );
    let mut config = McpConfig::default();
    config.servers.insert(
        "scope-fixture".into(),
        McpServerConfig {
            command: "./server".into(),
            args: vec!["-c".into(), script],
            env: [("STARTS".into(), root.join("starts").display().to_string())].into(),
            shared: true,
            transport: None,
            url: None,
            headers: HashMap::new(),
            enabled: None,
            disabled: None,
            timeout_secs: Some(5),
            oauth: None,
        },
    );
    config
}

#[test]
fn relative_shared_startup_and_foreign_session_configs_keep_their_owners() {
    let _guard = crate::storage::lock_test_env();
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let first = tempfile::tempdir().unwrap();
            let second = tempfile::tempdir().unwrap();
            let config = configuration(first.path(), "first");
            let foreign = configuration(second.path(), "second");
            let pool = Arc::new(SharedMcpPool::new_for_dir(
                config.clone(),
                Some(first.path().into()),
            ));
            assert_eq!(pool.connect_all().await.0, 1);
            assert_eq!(
                std::fs::read_to_string(first.path().join("starts"))
                    .unwrap()
                    .lines()
                    .count(),
                1
            );
            let mut manager = McpManager::with_config(foreign);
            manager.pool = Some(Arc::clone(&pool));
            manager.project_dir = Some(second.path().into());
            assert_eq!(manager.connect_all().await.unwrap().0, 1);
            assert!(manager.pool_handles.read().await.is_empty());
            assert_eq!(manager.owned_clients.read().await.len(), 1);
            assert_eq!(
                std::fs::read_to_string(second.path().join("starts"))
                    .unwrap()
                    .trim(),
                format!("{}|second", second.path().canonicalize().unwrap().display())
            );
            manager.disconnect_all().await;
            pool.disconnect_all().await;
            pool.connect_server("scope-fixture", &config.servers["scope-fixture"])
                .await
                .unwrap();
            assert_eq!(
                std::fs::read_to_string(first.path().join("starts"))
                    .unwrap()
                    .lines()
                    .count(),
                2
            );
            pool.disconnect_all().await;
        });
}

#[tokio::test]
async fn same_config_in_a_foreign_stdio_directory_is_owned_before_connecting() {
    let root = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let config = configuration(root.path(), "shared");
    let pool = SharedMcpPool::new_for_dir(config.clone(), Some(root.path().into()));
    let server = &config.servers["scope-fixture"];
    assert!(
        pool.matches_session_server("scope-fixture", server, None)
            .await
    );
    assert!(
        pool.matches_session_server("scope-fixture", server, Some(root.path()))
            .await
    );
    assert!(
        !pool
            .matches_session_server("scope-fixture", server, Some(other.path()))
            .await
    );
    let mut different = server.clone();
    different.env.insert("OTHER".into(), "value".into());
    assert!(
        !pool
            .matches_session_server("scope-fixture", &different, Some(root.path()))
            .await
    );
}

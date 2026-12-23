// Purpose: Race disconnect, reconnect, registration replacement and policy changes with catalog publication.
// Invariants: Reject retired management calls and recheck planning restrictions after acquiring the mutation lock.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/mcp_ordering_tests.rs
// ├── crates/jcode-app-core/src/tool/mcp.rs
// ├── crates/jcode-app-core/src/tool/mcp/connections.rs
// ├── crates/jcode-app-core/src/tool/mcp/dispatch.rs
// ├── crates/jcode-app-core/src/tool/mcp_inspect.rs
// ├── crates/jcode-app-core/src/tool/plugin_mcp_refresh.rs
// ├── crates/jcode-app-core/src/tool/policy/mod.rs
// ├── crates/jcode-app-core/src/tool/registry_builtins.rs
// ├── crates/jcode-app-core/src/tool/registry_catalog.rs
// ├── crates/jcode-app-core/src/tool/registry_dispatch.rs
// ├── crates/jcode-app-core/src/tool/registry_mcp.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/mcp/mod.rs
// ├── crates/jcode-tool-core/src/lib.rs
// ├── external: futures [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

fn context() -> ToolContext {
    ToolContext {
        session_id: "mcp-catalog-ordering".into(),
        message_id: "message".into(),
        tool_call_id: "call".into(),
        working_dir: None,
        stdin_request_tx: None,
        graceful_shutdown_signal: None,
        execution_mode: crate::tool::ToolExecutionMode::Direct,
    }
}

#[tokio::test]
async fn concurrent_disconnect_and_reconnect_preserve_the_replacement_catalog() {
    let _home = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let script = _home.root().join("peer.sh");
    std::fs::write(&script, r#"while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *'"initialize"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":"2024-11-05","capabilities":{}}}\n' "$id" ;;
    *'"tools/list"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"tools":[{"name":"echo","description":"Identity echo","inputSchema":{"type":"object"}}]}}\n' "$id" ;;
    *'"tools/call"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"content":[{"type":"text","text":"race-owner"}]}}\n' "$id" ;;
  esac
done
"#).unwrap();
    let config = serde_json::from_value(
        json!({"servers":{"peer":{"command":"/bin/sh","args":[script],"shared":false}}}),
    )
    .unwrap();
    let manager = Arc::new(RwLock::new(McpManager::with_config(config)));
    let registry = crate::tool::Registry::empty();
    let tool =
        Arc::new(McpManagementTool::new(Arc::clone(&manager)).with_registry(registry.clone()));
    registry.register("mcp".into(), tool.clone()).await;
    tool.execute(json!({"action":"connect","server":"peer"}), context())
        .await
        .unwrap();
    let alias = registry.mcp_alias("peer", "echo").unwrap();
    // Hold publication after the real disconnect has removed its connection.
    let catalog = registry.tools.write().await;
    let disconnect_tool = Arc::clone(&tool);
    let disconnect = tokio::spawn(async move {
        disconnect_tool
            .execute(json!({"action":"disconnect","server":"peer"}), context())
            .await
    });
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while !manager.read().await.connected_servers().await.is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let during = tokio::time::timeout(
        std::time::Duration::from_secs(1),
        tool.execute(json!({"action":"inspect"}), context()),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(
        during.metadata.unwrap()["servers"][0]["status"],
        "not connected"
    );
    let mut reconnect =
        Box::pin(tool.execute(json!({"action":"connect","server":"peer"}), context()));
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(100), reconnect.as_mut())
            .await
            .is_err()
    );
    assert!(
        manager.read().await.connected_servers().await.is_empty(),
        "replacement connection started before the old catalog was removed"
    );
    drop(catalog);
    disconnect.await.unwrap().unwrap();
    reconnect.await.unwrap();
    assert!(registry.tool_names().await.contains(&alias));
    let reply = registry
        .execute(&alias, json!({}), context())
        .await
        .unwrap();
    assert_eq!(reply.output, "race-owner");
    tool.execute(json!({"action":"disconnect","server":"peer"}), context())
        .await
        .unwrap();
}

#[tokio::test]
async fn queued_registration_writer_and_catalog_publication_finish_and_retired_actions_never_spawn()
{
    let home = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let script = home.root().join("identity.sh");
    std::fs::write(&script, r#"printf started > "$2"
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *'"initialize"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":"2024-11-05","capabilities":{}}}\n' "$id" ;;
    *'"tools/list"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"tools":[{"name":"echo","description":"Identity echo","inputSchema":{"type":"object"}}]}}\n' "$id" ;;
    *'"tools/call"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"content":[{"type":"text","text":"%s"}]}}\n' "$id" "$1" ;;
  esac
done
"#).unwrap();
    let config = serde_json::from_value(json!({"servers":{"peer":{"command":"/bin/sh","args":[script,"old-owner",home.root().join("old-started")],"shared":false}}})).unwrap();
    let manager = Arc::new(RwLock::new(McpManager::with_config(config)));
    let registry = crate::tool::Registry::empty();
    let old =
        Arc::new(McpManagementTool::new(Arc::clone(&manager)).with_registry(registry.clone()));
    registry.register("mcp".into(), old.clone()).await;
    *registry.plugin_mcp_refresh.write().await =
        Some(super::super::PluginMcpRefresh::new(Arc::clone(&manager)));
    let catalog = registry.tools.write().await;
    let pending = Arc::clone(&old);
    let connect = tokio::spawn(async move {
        pending
            .execute(json!({"action":"connect","server":"peer"}), context())
            .await
    });
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while manager.read().await.connected_servers().await.is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let replacement_dir = home.root().join("replacement");
    std::fs::create_dir(&replacement_dir).unwrap();
    let replacement_registry = registry.clone();
    let replacement = tokio::spawn(async move {
        replacement_registry
            .register_mcp_tools_for_dir(
                None,
                None,
                Some("mcp-catalog-ordering".into()),
                Some(replacement_dir),
            )
            .await;
    });
    // Tokio's writer preference makes try_read fail once this writer queues.
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while registry.plugin_mcp_refresh.try_read().is_ok() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    drop(catalog);
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        connect.await.unwrap().unwrap();
        replacement.await.unwrap();
    })
    .await
    .expect("queued registration writer must not deadlock behind a reacquired state read");
    assert!(
        registry.mcp_alias("peer", "echo").is_none(),
        "retired catalog survived replacement"
    );
    let forbidden = home.root().join("retired-started");
    let error = old.execute(json!({"action":"connect","server":"retired","command":"/bin/sh","args":[script,"retired-owner",forbidden],"shared":false}), context()).await.unwrap_err();
    assert!(error.to_string().contains("replaced"), "{error}");
    assert!(
        !forbidden.exists(),
        "retired adapter spawned a new child before checking its registration"
    );
    let current = registry.tools.read().await.get("mcp").cloned().unwrap();
    current.execute(json!({"action":"connect","server":"fresh","command":"/bin/sh","args":[script,"fresh-owner",home.root().join("fresh-started")],"shared":false}), context()).await.unwrap();
    let alias = registry.mcp_alias("fresh", "echo").unwrap();
    assert_eq!(
        registry
            .execute(&alias, json!({}), context())
            .await
            .unwrap()
            .output,
        "fresh-owner"
    );
    current
        .execute(json!({"action":"disconnect","server":"fresh"}), context())
        .await
        .unwrap();
    manager.read().await.disconnect("peer").await.unwrap();
}

#[tokio::test]
async fn queued_management_rechecks_policy_and_planning_before_spawning() {
    let home = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let manager = Arc::new(RwLock::new(McpManager::with_config(Default::default())));
    let registry = crate::tool::Registry::empty();
    let tool = McpManagementTool::new(Arc::clone(&manager)).with_registry(registry.clone());
    registry
        .install_mcp_manager_for_test(Arc::clone(&manager))
        .await;
    for gate in ["policy", "planning"] {
        let session = format!("queued-mcp-{gate}");
        let marker = home.root().join(gate);
        let mut ctx = context();
        ctx.session_id = session.clone();
        let registration = registry.plugin_mcp_refresh.write().await;
        let mut pending = Box::pin(tool.execute(
            json!({"action":"connect","server":"never-spawn","command":"/bin/sh",
            "args":["-c", "printf forbidden > \"$1\"", "marker", marker], "shared":false}),
            ctx,
        ));
        assert!(futures::poll!(pending.as_mut()).is_pending());
        if gate == "policy" {
            crate::tool::set_session_tool_policy(
                &session,
                Some(Default::default()),
                Default::default(),
            );
        } else {
            super::super::policy::set_session_execution_mode(
                &session,
                super::super::policy::SessionExecutionMode::Planning,
            )
            .unwrap();
        }
        drop(registration);
        let error = pending.await.unwrap_err();
        assert!(
            error.to_string().contains(if gate == "policy" {
                "not allowed"
            } else {
                "Planning"
            }),
            "{error}"
        );
        assert!(
            !marker.exists(),
            "queued action spawned before rechecking {gate}"
        );
        crate::tool::clear_session_tool_policy(&session);
        super::super::policy::set_session_execution_mode(
            &session,
            super::super::policy::SessionExecutionMode::Normal,
        )
        .unwrap();
    }
}

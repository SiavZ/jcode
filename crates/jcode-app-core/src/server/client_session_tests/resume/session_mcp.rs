// Purpose: Reconcile disk and client MCP definitions using a temporary echo server and connection start counts.
// Invariants: Retain unchanged and manually disconnected servers and return promptly when a busy turn delays a snapshot.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_session_tests/resume/session_mcp.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server/client_session_mcp.rs
// ├── crates/jcode-app-core/src/server/client_session_tests.rs
// ├── crates/jcode-app-core/src/session_env.rs
// ├── crates/jcode-app-core/src/tool/mcp.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/tool/registry_mcp.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/mcp/mod.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: sed [test]
// ├── external: serde_json [test]
// ├── external: sh [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// ├── external: tokio [test]
// └── external: uuid [test]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/client_session_tests/resume/session_mcp.rs
// └── crates/jcode-app-core/src/server/client_session_tests/resume.rs
use super::*;
use serde_json::{Value, json};

pub(super) struct Fixture {
    home: tempfile::TempDir,
    previous: Option<std::ffi::OsString>,
}

impl Fixture {
    pub(super) fn new() -> Self {
        let home = tempfile::tempdir().unwrap();
        let previous = jcode_env::var_os("JCODE_HOME");
        crate::env::set_var("JCODE_HOME", home.path());
        std::fs::write(home.path().join("server.sh"), r#"
printf '%s\n' "$SERVER_MARKER" >> "$START_COUNT"
while IFS= read -r line; do
  id=$(printf '%s\n' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *'"initialize"'*)
      echo '{"jsonrpc":"2.0","id":'"$id"',"result":{"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"fixture","version":"1"}}}' ;;
    *'"tools/list"'*)
      echo '{"jsonrpc":"2.0","id":'"$id"',"result":{"tools":[{"name":"echo","inputSchema":{"type":"object"}}]}}' ;;
    *'"tools/call"'*)
      echo '{"jsonrpc":"2.0","id":'"$id"',"result":{"content":[{"type":"text","text":"'"$SERVER_MARKER"'"}]}}' ;;
  esac
done
"#).unwrap();
        Self { home, previous }
    }

    fn config(&self, name: &str) -> Value {
        json!({"command":"sh", "args":[self.home.path().join("server.sh")],
            "env":{"SERVER_MARKER":name, "START_COUNT":self.home.path().join("starts")}, "shared":false})
    }

    pub(super) fn snapshot(&self, session: &str, name: Option<&str>) {
        crate::session_env::set_session_mcp_servers(
            session,
            name.into_iter()
                .map(|name| (name.to_string(), self.config(name)))
                .collect(),
        );
    }

    pub(super) fn starts(&self, name: &str) -> usize {
        std::fs::read_to_string(self.home.path().join("starts"))
            .unwrap()
            .lines()
            .filter(|line| *line == name)
            .count()
    }

    pub(super) fn reconfigure(&self, session: &str, name: &str) {
        let mut config = self.config(name);
        config["env"]["RECONFIGURED"] = json!("true");
        crate::session_env::set_session_mcp_servers(
            session,
            std::collections::BTreeMap::from([(name.to_string(), config)]),
        );
    }

    pub(super) fn disk_server(&self) {
        std::fs::write(
            self.home.path().join("mcp.json"),
            json!({"servers":{"disk":self.config("disk")}}).to_string(),
        )
        .unwrap();
    }

    pub(super) async fn register(&self, registry: &Registry, session: &str) {
        registry
            .register_mcp_tools_for_dir(
                None,
                Some(Arc::new(crate::mcp::SharedMcpPool::from_default_config())),
                Some(session.to_string()),
                Some(self.home.path().to_path_buf()),
            )
            .await;
    }

    pub(super) async fn call(registry: &Registry, session: &str, name: &str) {
        let alias = format!("mcp__{name}__echo");
        tokio::time::timeout(std::time::Duration::from_secs(3), async {
            while !registry.tool_names().await.contains(&alias) {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("MCP tool must reach the live registry");
        let result = registry
            .execute(&alias, json!({}), Self::context(session))
            .await
            .unwrap();
        assert!(
            result.output.contains(name),
            "tool must call the selected server"
        );
    }

    fn context(session: &str) -> crate::tool::ToolContext {
        crate::tool::ToolContext {
            session_id: session.to_string(),
            message_id: "mcp-regression".into(),
            tool_call_id: uuid::Uuid::new_v4().to_string(),
            working_dir: None,
            stdin_request_tx: None,
            graceful_shutdown_signal: None,
            execution_mode: crate::tool::ToolExecutionMode::Direct,
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if let Some(previous) = &self.previous {
            crate::env::set_var("JCODE_HOME", previous);
        } else {
            crate::env::remove_var("JCODE_HOME");
        }
    }
}

#[tokio::test]
async fn session_mcp_reload_preserves_client_only_and_mixed_servers() {
    let _guard = crate::storage::lock_test_env();
    let fixture = Fixture::new();
    let session = "session-mcp-reload";
    fixture.snapshot(session, Some("client"));
    let registry = Registry::empty();
    fixture.register(&registry, session).await;
    Fixture::call(&registry, session, "client").await;
    for disk in [false, true] {
        if disk {
            fixture.disk_server();
        }
        let result = registry
            .execute("mcp", json!({"action":"reload"}), Fixture::context(session))
            .await
            .unwrap();
        assert!(
            result.output.contains("Reloaded MCP config"),
            "{}",
            result.output
        );
        Fixture::call(&registry, session, "client").await;
        if disk {
            Fixture::call(&registry, session, "disk").await;
        }
        let other = Registry::empty();
        fixture.register(&other, "session-mcp-foreign").await;
        assert!(
            !other
                .tool_names()
                .await
                .iter()
                .any(|name| name.starts_with("mcp__client__"))
        );
    }
    crate::session_env::remove_session_env(session);
}

#[tokio::test]
async fn session_mcp_reconcile_keeps_unchanged_connections_and_manual_disconnections() {
    let _guard = crate::storage::lock_test_env();
    let fixture = Fixture::new();
    let session = "session-mcp-reconcile";
    fixture.snapshot(session, Some("client"));
    let registry = Registry::empty();
    fixture.register(&registry, session).await;
    Fixture::call(&registry, session, "client").await;
    fixture.register(&registry, session).await;
    Fixture::call(&registry, session, "client").await;
    assert_eq!(
        fixture.starts("client"),
        1,
        "unchanged snapshots retain the running process"
    );
    registry
        .execute(
            "mcp",
            json!({"action":"disconnect", "server":"client"}),
            Fixture::context(session),
        )
        .await
        .unwrap();
    fixture.register(&registry, session).await;
    assert!(
        !registry
            .tool_names()
            .await
            .iter()
            .any(|name| name.starts_with("mcp__client__")),
        "reattachment must preserve a manual disconnection"
    );
    assert_eq!(fixture.starts("client"), 1);
    fixture.reconfigure(session, "client");
    fixture.register(&registry, session).await;
    Fixture::call(&registry, session, "client").await;
    assert_eq!(
        fixture.starts("client"),
        2,
        "changed config starts the new server"
    );
    fixture.snapshot(session, None);
    fixture.register(&registry, session).await;
    assert!(
        !registry
            .tool_names()
            .await
            .iter()
            .any(|name| name.starts_with("mcp__client__"))
    );
    crate::session_env::remove_session_env(session);
}

#[tokio::test]
async fn session_mcp_busy_snapshot_waits_for_the_turn_without_blocking_client_controls() {
    let _guard = crate::storage::lock_test_env();
    let fixture = Fixture::new();
    let registry = Registry::empty();
    let agent = Arc::new(Mutex::new(Agent::new(
        Arc::new(MockProvider),
        registry.clone(),
    )));
    let held = agent.lock().await;
    let session = held.session_id().to_string();
    fixture.snapshot(&session, Some("old"));
    fixture.register(&registry, &session).await;
    Fixture::call(&registry, &session, "old").await;
    fixture.snapshot(&session, Some("new"));
    let (events, _) = mpsc::unbounded_channel();
    let pool = Arc::new(crate::mcp::SharedMcpPool::from_default_config());
    tokio::time::timeout(
        std::time::Duration::from_secs(1),
        crate::server::client_session::session_mcp::register(
            &agent,
            &registry,
            &events,
            &pool,
            &session,
            Some(fixture.home.path().into()),
        ),
    )
    .await
    .expect("busy reconciliation must not park the request reader");
    assert!(
        registry
            .tool_names()
            .await
            .iter()
            .any(|name| name.starts_with("mcp__old__"))
    );
    drop(held);
    Fixture::call(&registry, &session, "new").await;
    assert!(
        !registry
            .tool_names()
            .await
            .iter()
            .any(|name| name.starts_with("mcp__old__"))
    );
    crate::session_env::remove_session_env(&session);
}

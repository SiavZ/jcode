// Purpose: Check per-session channel delivery, client identity and ownership after a session clear.
// Invariants: Channel servers cannot share their message destination or inherit the daemon agent identity.
// Outbound module/file tree:
// crates/jcode-base/src/mcp/manager_channel_tests.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/hooks/context.rs
// ├── crates/jcode-base/src/mcp/manager.rs
// ├── crates/jcode-base/src/mcp/manager/connect.rs
// ├── crates/jcode-base/src/mcp/pool.rs
// ├── crates/jcode-base/src/mcp/protocol.rs
// ├── crates/jcode-base/src/mcp/protocol/config.rs
// ├── external: std [test]
// └── external: tokio [test]
use super::*;
/// claude-peers style server: declares `claude/channel` and pushes one
/// channel message right after listing tools.
#[tokio::test]
async fn channel_server_runs_per_session_and_delivers_to_its_session() {
    // Session children never carry a yaran id inherited from the daemon.
    channel_server_case("daemon", None, false).await;
}

/// `/clear` gives a connection a new session but keeps the servers the old
/// one owned. Their pushes must reach the new session: the old one is
/// retired, and a push queued for it was lost without a word (1.12.2026).
#[tokio::test]
async fn channel_pushes_follow_the_session_after_a_clear() {
    channel_server_case("rebind", None, true).await;
}

/// A session serving a yaran agent's client hands its MCP children that
/// agent's id, so yaran finds the session's claude-peers registration by
/// identity even when another jcode session shares the directory.
#[tokio::test]
async fn channel_server_children_speak_as_the_client_agent() {
    let env = vec![("YARAN_SESSION_ID".to_string(), "agent-7".to_string())];
    crate::hooks::with_client_terminal_env(
        env,
        channel_server_case("client", Some("agent-7"), false),
    )
    .await;
}

async fn channel_server_case(tag: &str, client_agent: Option<&str>, rebind: bool) {
    let script = r#"
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *'"initialize"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":"2024-11-05","capabilities":{"experimental":{"claude/channel":{}}},"serverInfo":{"name":"peers","version":"0"}}}\n' "$id"
      ;;
    *'"tools/list"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"tools":[]}}\n' "$id"
      printf '{"jsonrpc":"2.0","method":"notifications/claude/channel","params":{"content":"ping from peer","meta":{"from_id":"abc123","from_cwd":"/tmp/x \\"q\\"","child":"%s[%s]"}}}\n' "$JCODE_MCP_CHANNEL_SESSION" "$YARAN_SESSION_ID"
      ;;
  esac
done
"#;
    let name = format!("peers-test-{tag}-{}", std::process::id());
    let session_id = format!("session-{name}");
    let mut config = McpConfig::default();
    config.servers.insert(
        name.clone(),
        McpServerConfig {
            command: "/bin/sh".to_string(),
            args: vec!["-c".to_string(), script.to_string()],
            env: Default::default(),
            shared: true,
            transport: None,
            url: None,
            headers: HashMap::new(),
            enabled: None,
            disabled: None,
            timeout_secs: Some(10),
            oauth: None,
        },
    );
    let pool = Arc::new(SharedMcpPool::new(config.clone()));
    let mut manager = McpManager::with_config(config);
    manager.pool = Some(Arc::clone(&pool));
    manager.session_id = std::sync::Mutex::new(session_id.clone());
    let mut events = crate::bus::Bus::global().subscribe();

    let (_, failures) = manager.connect_all().await.unwrap();
    assert!(failures.is_empty(), "{failures:?}");
    assert!(super::super::pool::is_per_session_server(&name));
    assert!(pool.get_handle(&name).await.is_none());
    assert!(manager.owned_clients.read().await.contains_key(&name));

    let notification = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            if let Ok(crate::bus::BusEvent::PeerMessageReceived(event)) = events.recv().await
                && event.session_id == session_id
            {
                return event.notification;
            }
        }
    })
    .await
    .expect("channel message reaches the owning session");
    assert!(
        notification.starts_with(&format!("<channel source=\"{name}\" ")),
        "{notification}"
    );
    assert!(
        notification.contains(r#"from_id="abc123""#),
        "{notification}"
    );
    assert!(
        notification.contains(r#"from_cwd="/tmp/x &quot;q&quot;""#),
        "{notification}"
    );
    assert!(
        notification.contains("\nping from peer\n</channel>"),
        "{notification}"
    );
    // Session children are marked for yaran and carry the client's agent.
    let agent = client_agent.unwrap_or_default();
    assert!(
        notification.contains(&format!(r#"child="{session_id}[{agent}]""#)),
        "{notification}"
    );

    if rebind {
        // The server pushes again on every tools/list.
        let cleared = format!("{session_id}-cleared");
        manager.rebind_session(&cleared).await;
        let handle = manager.owned_clients.read().await[&name].handle();
        handle.refresh_tools().await.unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            loop {
                if let Ok(crate::bus::BusEvent::PeerMessageReceived(event)) = events.recv().await
                    && event.session_id == cleared
                {
                    return;
                }
            }
        })
        .await
        .expect("channel message reaches the session that replaced it");
    }

    manager.disconnect_all().await;
}

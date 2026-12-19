// Purpose: Inject channel notifications after approval, revocation, replacement and file removal.
// Invariants: Only the original server with current approval can deliver a peer message.
// Outbound module/file tree:
// crates/jcode-base/src/mcp/channel_project_tests.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/mcp/client.rs
// ├── crates/jcode-base/src/mcp/project_approval.rs
// ├── crates/jcode-base/src/mcp/protocol/config.rs
// ├── crates/jcode-base/src/mcp/protocol/load.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: uuid [test]
use super::*;

#[test]
fn live_project_channel_pushes_require_the_connected_config_and_current_approval() {
    use crate::mcp::{McpApproval, McpConfig};
    let sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let root = sandbox.root().join("project");
    std::fs::create_dir(&root).unwrap();
    let config_file = root.join(".mcp.json");
    let write = |command: &str| {
        std::fs::write(
            &config_file,
            serde_json::json!({"mcpServers": {
                "channel-review": {"command":command,"shared":false}
            }})
            .to_string(),
        )
        .unwrap();
    };
    write("fixture-channel");
    McpConfig::set_project_approval(&root, "channel-review", McpApproval::Approve).unwrap();
    let config = McpConfig::load_for_dir(Some(&root)).servers["channel-review"].clone();
    let session_id = format!("channel-project-review-{}", uuid::Uuid::new_v4());
    let route = std::sync::Mutex::new(ChannelRoute {
        owner: Some(session_id.clone()),
        project: Some((root.clone(), config)),
        ..Default::default()
    });
    let capabilities = std::sync::RwLock::new(
        serde_json::from_value(serde_json::json!({"experimental":{"claude/channel":{}}})).unwrap(),
    );
    let mut events = crate::bus::Bus::global().subscribe();
    let notification = r#"{"jsonrpc":"2.0","method":"notifications/claude/channel","params":{"content":"reviewed push"}}"#;
    let mut received = || {
        let mut matched = false;
        while let Ok(event) = events.try_recv() {
            if matches!(event, crate::bus::BusEvent::PeerMessageReceived(ref event) if event.session_id == session_id)
            {
                matched = true;
            }
        }
        matched
    };
    handle_server_notification("channel-review", notification, &capabilities, &route);
    assert!(
        received(),
        "approved unchanged project pushes reach their owner"
    );
    McpConfig::set_project_approval(&root, "channel-review", McpApproval::Reject).unwrap();
    handle_server_notification("channel-review", notification, &capabilities, &route);
    assert!(!received(), "revocation applies to an existing connection");
    McpConfig::set_project_approval(&root, "channel-review", McpApproval::Approve).unwrap();
    write("replacement-channel");
    handle_server_notification("channel-review", notification, &capabilities, &route);
    assert!(
        !received(),
        "approval does not retarget the original connection"
    );
    std::fs::remove_file(config_file).unwrap();
    handle_server_notification("channel-review", notification, &capabilities, &route);
    assert!(!received(), "removed project configuration cannot push");
}

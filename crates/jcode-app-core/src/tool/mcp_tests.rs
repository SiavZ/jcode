// Purpose: Exercise management schemas, local server configuration, alias mapping and OAuth isolation.
// Invariants: Restore project configuration and prefer server-scoped authentication while retaining legacy URL fallback.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/mcp_tests.rs
// ├── crates/jcode-app-core/src/tool/mcp.rs
// ├── crates/jcode-app-core/src/tool/mcp/connections.rs
// ├── crates/jcode-app-core/src/tool/mcp/dispatch.rs
// ├── crates/jcode-app-core/src/tool/mcp_inspect.rs
// ├── crates/jcode-app-core/src/tool/mcp_tests/discovery.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/mcp/mod.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-tool-core/src/lib.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;
use crate::tool::Tool;
use std::fs;
use std::path::PathBuf;

fn create_test_tool() -> McpManagementTool {
    // Use an explicit empty config so tests are hermetic: McpManager::new()
    // would load the developer's real ~/.jcode/mcp.json, and list output
    // now includes configured-but-not-connected servers (issue #436).
    let manager = Arc::new(RwLock::new(McpManager::with_config(
        crate::mcp::McpConfig::default(),
    )));
    McpManagementTool::new(manager)
}

fn create_test_context() -> ToolContext {
    ToolContext {
        session_id: "test-session".to_string(),
        message_id: "test-message".to_string(),
        tool_call_id: "test-tool-call".to_string(),
        working_dir: None,
        stdin_request_tx: None,
        graceful_shutdown_signal: None,
        execution_mode: crate::tool::ToolExecutionMode::Direct,
    }
}

struct LocalMcpConfigGuard {
    path: PathBuf,
    backup: Option<String>,
    created_dir: bool,
}

impl LocalMcpConfigGuard {
    fn new(content: &str) -> std::io::Result<Self> {
        let path = PathBuf::from(".jcode/mcp.json");
        let dir = path
            .parent()
            .ok_or_else(|| std::io::Error::other("missing parent"))?;
        let created_dir = if !dir.exists() {
            fs::create_dir_all(dir)?;
            true
        } else {
            false
        };
        let backup = if path.exists() {
            Some(fs::read_to_string(&path)?)
        } else {
            None
        };
        fs::write(&path, content)?;
        Ok(Self {
            path,
            backup,
            created_dir,
        })
    }
}

impl Drop for LocalMcpConfigGuard {
    fn drop(&mut self) {
        match &self.backup {
            Some(content) => {
                let _ = fs::write(&self.path, content);
            }
            None => {
                let _ = fs::remove_file(&self.path);
                if self.created_dir
                    && let Some(dir) = self.path.parent()
                {
                    let _ = fs::remove_dir(dir);
                }
            }
        }
    }
}

#[test]
fn test_tool_name() {
    let tool = create_test_tool();
    assert_eq!(tool.name(), "mcp");
}

#[test]
fn test_tool_description() {
    let tool = create_test_tool();
    assert!(tool.description().contains("MCP"));
    assert!(tool.description().contains("Model Context Protocol"));
}

#[test]
fn test_parameters_schema() {
    let tool = create_test_tool();
    let schema = tool.parameters_schema();
    assert_eq!(schema["type"], "object");
    assert!(schema["properties"]["action"].is_object());
    assert!(schema["properties"]["server"].is_object());
    assert!(schema["properties"]["command"].is_object());
    assert_eq!(schema["required"], json!(["action"]));
    assert!(
        schema["properties"]["action"]["enum"]
            .as_array()
            .unwrap()
            .contains(&json!("search"))
    );
    assert!(
        schema["properties"]["action"]["enum"]
            .as_array()
            .unwrap()
            .contains(&json!("call"))
    );
    assert_eq!(
        schema["properties"]["arguments"]["additionalProperties"],
        true
    );
}

#[path = "mcp_tests/discovery.rs"]
mod discovery;

#[tokio::test]
async fn test_list_empty() {
    let tool = create_test_tool();
    let ctx = create_test_context();
    let input = json!({"action": "list"});

    let result = tool.execute(input, ctx).await.unwrap();
    assert!(result.output.contains("No MCP servers connected"));
}

#[tokio::test]
async fn test_list_shows_disabled_configured_server() {
    // Issue #436: disabled servers stay visible in the list with their
    // state, so users can see and enable them on demand.
    let mut config = crate::mcp::McpConfig::default();
    config.servers.insert(
        "off-server".to_string(),
        McpServerConfig {
            command: "some-bin".to_string(),
            args: vec![],
            env: HashMap::new(),
            shared: true,
            transport: None,
            url: None,
            headers: HashMap::new(),
            enabled: Some(false),
            disabled: None,
            timeout_secs: None,
            oauth: None,
        },
    );
    let manager = Arc::new(RwLock::new(McpManager::with_config(config)));
    let tool = McpManagementTool::new(manager);
    let ctx = create_test_context();

    let result = tool.execute(json!({"action": "list"}), ctx).await.unwrap();
    assert!(
        result.output.contains("off-server"),
        "disabled server must be listed: {}",
        result.output
    );
    assert!(
        result.output.contains("disabled in config"),
        "disabled state must be visible: {}",
        result.output
    );
}

#[tokio::test]
async fn test_connect_missing_server() {
    let tool = create_test_tool();
    let ctx = create_test_context();
    let input = json!({"action": "connect", "command": "/bin/test"});

    let result = tool.execute(input, ctx).await;
    assert!(result.is_err());
    assert!(result.unwrap_err().to_string().contains("server"));
}

const STATUS_TEST_RESOURCE: &str = "https://example.com/mcp";

fn oauth_status_test_tool(stored_keys: &[&str]) -> McpManagementTool {
    let servers: serde_json::Map<String, Value> = stored_keys
        .iter()
        .map(|key| {
            (
                (*key).to_string(),
                json!({
                    "client_id": "test",
                    "token_endpoint": "http://127.0.0.1:1/token",
                    "access_token": "secret-access",
                    "refresh_token": "secret-refresh",
                    "expires_at": 1,
                    "resource": STATUS_TEST_RESOURCE
                }),
            )
        })
        .collect();
    crate::storage::write_json_secret(
        &crate::storage::jcode_dir().unwrap().join("mcp-oauth.json"),
        &json!({"version": 1, "servers": servers}),
    )
    .unwrap();
    let config = serde_json::from_value(json!({"servers": {
        "alpha": {"url": STATUS_TEST_RESOURCE},
        "beta": {"url": STATUS_TEST_RESOURCE},
        "static": {
            "url": STATUS_TEST_RESOURCE,
            "headers": {"aUtHoRiZaTiOn": "Bearer secret-static"}
        }
    }}))
    .unwrap();
    McpManagementTool::new(Arc::new(RwLock::new(McpManager::with_config(config))))
}

#[tokio::test]
async fn management_status_isolates_same_url_server_oauth_credentials() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let tool = oauth_status_test_tool(&["https://example.com/mcp#server=alpha"]);
    let mut statuses = Vec::new();

    for server in ["alpha", "beta"] {
        let output = tool
            .execute(
                json!({"action": "status", "server": server}),
                create_test_context(),
            )
            .await
            .unwrap();
        statuses.push(output.output.contains("OAuth credentials stored ("));
    }

    assert_eq!(statuses, vec![true, false]);
}

#[tokio::test]
async fn inspect_isolates_same_url_server_oauth_credentials() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let tool = oauth_status_test_tool(&["https://example.com/mcp#server=alpha"]);

    let output = tool.inspect_servers().await.unwrap();
    let servers = output.metadata.unwrap()["servers"].clone();
    let auth: Vec<_> = servers
        .as_array()
        .unwrap()
        .iter()
        .filter(|server| server["name"] != "static")
        .map(|server| (server["name"].clone(), server["auth"].clone()))
        .collect();

    assert_eq!(
        auth,
        vec![
            (json!("alpha"), json!("authenticated")),
            (json!("beta"), json!("not authenticated"))
        ]
    );
}

#[tokio::test]
async fn management_status_falls_back_to_legacy_url_oauth_credentials() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let tool = oauth_status_test_tool(&[STATUS_TEST_RESOURCE]);
    let mut statuses = Vec::new();

    for server in ["alpha", "beta"] {
        let output = tool
            .execute(
                json!({"action": "status", "server": server}),
                create_test_context(),
            )
            .await
            .unwrap();
        statuses.push(output.output.contains("OAuth credentials stored ("));
    }

    assert_eq!(statuses, vec![true, true]);
}

#[tokio::test]
async fn inspect_falls_back_to_legacy_url_oauth_credentials() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let tool = oauth_status_test_tool(&[STATUS_TEST_RESOURCE]);

    let output = tool.inspect_servers().await.unwrap();
    let servers = output.metadata.unwrap()["servers"].clone();
    let auth: Vec<_> = servers
        .as_array()
        .unwrap()
        .iter()
        .filter(|server| server["name"] != "static")
        .map(|server| server["auth"].clone())
        .collect();

    assert_eq!(auth, vec![json!("authenticated"), json!("authenticated")]);
}

#[tokio::test]
async fn management_status_static_header_takes_precedence_over_server_oauth() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let tool = oauth_status_test_tool(&["https://example.com/mcp#server=static"]);

    let output = tool
        .execute(
            json!({"action": "status", "server": "static"}),
            create_test_context(),
        )
        .await
        .unwrap();

    assert!(
        output
            .output
            .contains("Static Authorization header configured (takes precedence over OAuth)"),
        "{}",
        output.output
    );
}

#[tokio::test]
async fn inspect_static_header_authenticates_without_server_oauth() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let tool = oauth_status_test_tool(&["https://example.com/mcp#server=alpha"]);

    let output = tool.inspect_servers().await.unwrap();
    let servers = output.metadata.unwrap()["servers"].clone();
    let static_server = servers
        .as_array()
        .unwrap()
        .iter()
        .find(|server| server["name"] == "static")
        .unwrap();

    assert_eq!(static_server["auth"], "authenticated");
}

#[tokio::test]
async fn test_connect_missing_command() {
    let tool = create_test_tool();
    let ctx = create_test_context();
    let input = json!({"action": "connect", "server": "test"});

    let result = tool.execute(input, ctx).await;
    assert!(result.is_err());
    assert!(result.unwrap_err().to_string().contains("command"));
}

#[tokio::test]
async fn test_disconnect_not_connected() {
    let tool = create_test_tool();
    let ctx = create_test_context();
    let input = json!({"action": "disconnect", "server": "nonexistent"});

    let result = tool.execute(input, ctx).await.unwrap();
    assert!(result.output.contains("not connected"));
}

#[tokio::test]
async fn test_unknown_action() {
    let tool = create_test_tool();
    let ctx = create_test_context();
    let input = json!({"action": "invalid_action"});

    let result = tool.execute(input, ctx).await.unwrap();
    assert!(result.output.contains("Unknown action"));
}

#[tokio::test]
async fn test_reload_empty_config() {
    let _guard =
        LocalMcpConfigGuard::new("{\"servers\":{}}").expect("create temporary .jcode/mcp.json");
    let tool = create_test_tool();
    let ctx = create_test_context();
    let input = json!({"action": "reload"});

    let result = tool.execute(input, ctx).await.unwrap();
    // With config merging, global config may have servers.
    // If both are empty: "No servers found in config"
    // If global has servers: "Reloaded MCP config" (may show connection failures)
    assert!(
        result.output.contains("No servers")
            || result.output.contains("Empty config")
            || result.output.contains("Connected servers: 0")
            || result.output.contains("Reloaded MCP config")
    );
}

#[test]
fn mcp_call_maps_a_guessed_t3_server_to_t3_code() {
    let only_t3_code = |name: &str| name == "t3-code";
    assert_eq!(server_alias("t3", only_t3_code), Some("t3-code"));
    assert_eq!(server_alias("t3-code", only_t3_code), None);
    let both = |name: &str| matches!(name, "t3" | "t3-code");
    assert_eq!(server_alias("t3", both), None);
    assert_eq!(server_alias("t3", |_| false), None);
}

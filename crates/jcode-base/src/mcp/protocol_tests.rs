// Purpose: Verify request and notification encoding, response decoding, timeout defaults and transport inference.
// Invariants: Avoid exposing URL credentials, preserve disabled settings on round trip and render unfamiliar content safely.
// Outbound module/file tree:
// crates/jcode-base/src/mcp/protocol_tests.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/mcp/protocol.rs
// ├── crates/jcode-base/src/mcp/protocol/config.rs
// ├── crates/jcode-base/src/mcp/protocol/environment_tests.rs
// ├── crates/jcode-base/src/mcp/protocol/import_tests.rs
// ├── crates/jcode-base/src/mcp/protocol/load.rs
// ├── crates/jcode-base/src/mcp/protocol/precedence_tests.rs
// ├── crates/jcode-base/src/mcp/protocol/rpc.rs
// ├── crates/jcode-base/src/mcp/tool.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: jcode_env [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tempfile [test]
use super::*;

#[test]
fn issue_790_load_uses_process_cwd_while_unbound_load_for_dir_does_not() {
    let _guard = crate::storage::lock_test_env();
    let original_cwd = std::env::current_dir().expect("current cwd");
    let previous_home = jcode_env::var_os("JCODE_HOME");
    let home = tempfile::tempdir().expect("home tempdir");
    let project = tempfile::tempdir().expect("project tempdir");
    let other_project = tempfile::tempdir().expect("other project tempdir");
    crate::env::set_var("JCODE_HOME", home.path());
    std::env::set_current_dir(project.path()).expect("set project cwd");
    std::fs::write(
        project.path().join(".mcp.json"),
        r#"{"mcpServers":{"cwd-only":{"command":"cwd-server"}}}"#,
    )
    .expect("write project MCP config");
    std::fs::write(
        other_project.path().join(".mcp.json"),
        r#"{"mcpServers":{"other-cwd-only":{"command":"other-cwd-server"}}}"#,
    )
    .expect("write other project MCP config");

    let result = std::panic::catch_unwind(|| {
        let unbound = McpConfig::load_for_dir(None);
        assert!(!unbound.servers.contains_key("cwd-only"));

        let default = McpConfig::load();
        assert!(default.servers.contains_key("cwd-only"));
        assert!(!default.servers.contains_key("other-cwd-only"));

        std::env::set_current_dir(other_project.path()).expect("set other project cwd");
        let other_default = McpConfig::load();
        assert!(!other_default.servers.contains_key("cwd-only"));
        assert!(other_default.servers.contains_key("other-cwd-only"));

        let bound = McpConfig::load_for_dir(Some(project.path()));
        assert!(bound.servers.contains_key("cwd-only"));
        assert!(!bound.servers.contains_key("other-cwd-only"));
    });

    std::env::set_current_dir(original_cwd).expect("restore cwd");
    if let Some(previous_home) = previous_home {
        crate::env::set_var("JCODE_HOME", previous_home);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
    result.expect("MCP cwd isolation assertions");
}

#[test]
fn test_json_rpc_request_serialization() {
    let request = JsonRpcRequest::new(1, "tools/list", None);
    let json = serde_json::to_string(&request).unwrap();
    assert!(json.contains("\"jsonrpc\":\"2.0\""));
    assert!(json.contains("\"id\":1"));
    assert!(json.contains("\"method\":\"tools/list\""));
}

#[test]
fn test_json_rpc_notification_serialization_omits_id() {
    let notification = JsonRpcNotification::new("notifications/initialized", None);
    let value = serde_json::to_value(notification).unwrap();
    assert_eq!(value["jsonrpc"], "2.0");
    assert_eq!(value["method"], "notifications/initialized");
    assert!(value.get("id").is_none());
    assert!(value.get("params").is_none());
}

#[test]
fn test_json_rpc_response_deserialization() {
    let json = r#"{"jsonrpc":"2.0","id":1,"result":{"tools":[]}}"#;
    let response: JsonRpcResponse = serde_json::from_str(json).unwrap();
    assert_eq!(response.id, Some(1));
    assert!(response.result.is_some());
    assert!(response.error.is_none());
}

#[test]
fn test_json_rpc_error_response() {
    let json = r#"{"jsonrpc":"2.0","id":1,"error":{"code":-32600,"message":"Invalid Request"}}"#;
    let response: JsonRpcResponse = serde_json::from_str(json).unwrap();
    assert!(response.error.is_some());
    let err = response.error.unwrap();
    assert_eq!(err.code, -32600);
    assert_eq!(err.message, "Invalid Request");
}

#[test]
fn test_mcp_config_deserialization() {
    let json = r#"{
            "servers": {
                "test-server": {
                    "command": "/usr/bin/test-mcp",
                    "args": ["--port", "8080"],
                    "env": {"API_KEY": "secret"}
                }
            }
        }"#;
    let config: McpConfig = serde_json::from_str(json).unwrap();
    assert_eq!(config.servers.len(), 1);
    let server = config.servers.get("test-server").unwrap();
    assert_eq!(server.command, "/usr/bin/test-mcp");
    assert_eq!(server.args, vec!["--port", "8080"]);
    assert_eq!(server.env.get("API_KEY"), Some(&"secret".to_string()));
}

#[test]
fn test_mcp_config_timeout_secs_defaults_to_none_and_accepts_override() {
    // Issues #802 / #1174: per-server reply timeout. Absent keeps the 30s
    // default; an explicit value is honored.
    let json = r#"{
            "mcpServers": {
                "fast": {"command": "fast-mcp"},
                "slow": {"command": "slow-mcp", "timeout_secs": 120}
            }
        }"#;
    let config: McpConfig = serde_json::from_str(json).unwrap();
    let fast = config.servers.get("fast").unwrap();
    let slow = config.servers.get("slow").unwrap();
    assert_eq!(fast.timeout_secs, None);
    assert_eq!(slow.timeout_secs, Some(120));
    assert_eq!(
        crate::mcp::request_timeout_for(fast),
        crate::mcp::DEFAULT_MCP_REQUEST_TIMEOUT
    );
    assert_eq!(
        crate::mcp::request_timeout_for(slow),
        std::time::Duration::from_secs(120)
    );
    // Zero is treated as "unset" rather than an instant timeout.
    let zero = McpServerConfig {
        timeout_secs: Some(0),
        ..slow.clone()
    };
    assert_eq!(
        crate::mcp::request_timeout_for(&zero),
        crate::mcp::DEFAULT_MCP_REQUEST_TIMEOUT
    );
}

#[test]
fn test_mcp_config_empty() {
    let json = r#"{}"#;
    let config: McpConfig = serde_json::from_str(json).unwrap();
    assert!(config.servers.is_empty());
}

#[test]
fn test_mcp_config_accepts_claude_mcp_servers_key() {
    // Claude Code uses `mcpServers`, not `servers`.
    let json = r#"{
            "mcpServers": {
                "claude-server": {
                    "command": "npx",
                    "args": ["-y", "some-mcp"]
                }
            }
        }"#;
    let config: McpConfig = serde_json::from_str(json).unwrap();
    assert_eq!(config.servers.len(), 1);
    let server = config.servers.get("claude-server").unwrap();
    assert_eq!(server.command, "npx");
    assert!(server.is_stdio());
}

#[test]
fn test_mcp_http_server_is_not_stdio() {
    let json = r#"{
            "mcpServers": {
                "remote": {
                    "type": "http",
                    "url": "https://example.com/mcp"
                }
            }
        }"#;
    let config: McpConfig = serde_json::from_str(json).unwrap();
    let server = config.servers.get("remote").unwrap();
    assert!(!server.is_stdio());
    assert_eq!(server.url.as_deref(), Some("https://example.com/mcp"));
    assert!(server.is_runnable());
    assert_eq!(
        server.remote_transport(),
        Some(RemoteTransport::StreamableHttp)
    );
}

#[test]
fn remote_transport_inference_respects_explicit_type() {
    let parse = |value| serde_json::from_value::<McpServerConfig>(value).unwrap();
    assert_eq!(
        parse(serde_json::json!({"url": "https://example.com/mcp"})).remote_transport(),
        Some(RemoteTransport::StreamableHttp)
    );
    assert_eq!(
        parse(serde_json::json!({"type": " SSE ", "url": "https://example.com/mcp"}))
            .remote_transport(),
        Some(RemoteTransport::LegacySse)
    );
    for kind in ["stdio", "websocket", "unknown"] {
        let config = parse(serde_json::json!({"type": kind, "url": "https://example.com/mcp"}));
        assert!(!config.is_runnable(), "explicit {kind} must not infer HTTP");
        assert!(config.remote_transport().is_none());
    }
    let unknown = parse(serde_json::json!({"type": "unknown", "command": "do-not-spawn"}));
    assert!(!unknown.is_runnable());
    let local =
        parse(serde_json::json!({"command": "local-server", "url": "https://example.com/mcp"}));
    assert!(local.is_stdio());
    assert!(local.remote_transport().is_none());
    assert!(!parse(serde_json::json!({"type": "http"})).is_runnable());
}

#[test]
fn remote_display_target_does_not_expose_url_credentials() {
    let config: McpServerConfig = serde_json::from_value(serde_json::json!({
        "url": "https://user:secret@example.com/mcp?token=secret#secret",
    }))
    .unwrap();
    assert_eq!(config.display_target(), "http https://example.com/mcp");
    let opaque: McpServerConfig = serde_json::from_value(serde_json::json!({
        "url": "mailto:user:secret@example.com?token=secret",
    }))
    .unwrap();
    assert_eq!(opaque.display_target(), "http [invalid URL]");
}

#[test]
fn test_server_enabled_defaults_true() {
    // Existing configs without the flag keep current behavior (issue #436).
    let json = r#"{"servers":{"srv":{"command":"bin"}}}"#;
    let config: McpConfig = serde_json::from_str(json).unwrap();
    assert!(config.servers.get("srv").unwrap().is_enabled());
}

#[test]
fn test_server_enabled_false_opencode_style() {
    let json = r#"{"servers":{"srv":{"command":"bin","enabled":false}}}"#;
    let config: McpConfig = serde_json::from_str(json).unwrap();
    assert!(!config.servers.get("srv").unwrap().is_enabled());
}

#[test]
fn test_server_disabled_true_claude_style() {
    let json = r#"{"mcpServers":{"srv":{"command":"bin","disabled":true}}}"#;
    let config: McpConfig = serde_json::from_str(json).unwrap();
    assert!(!config.servers.get("srv").unwrap().is_enabled());
}

#[test]
fn test_server_disabled_wins_over_enabled() {
    // `disabled` (Claude Code style) wins when both spellings are present.
    let json = r#"{"servers":{"srv":{"command":"bin","enabled":true,"disabled":true}}}"#;
    let config: McpConfig = serde_json::from_str(json).unwrap();
    assert!(!config.servers.get("srv").unwrap().is_enabled());

    let json = r#"{"servers":{"srv":{"command":"bin","enabled":false,"disabled":false}}}"#;
    let config: McpConfig = serde_json::from_str(json).unwrap();
    assert!(config.servers.get("srv").unwrap().is_enabled());
}

#[test]
fn test_disabled_server_survives_save_roundtrip() {
    // Disabled servers must stay in config (kept, not spawned), including
    // through a save/load cycle.
    let json = r#"{"servers":{"off":{"command":"bin","enabled":false}}}"#;
    let config: McpConfig = serde_json::from_str(json).unwrap();
    let temp = tempfile::tempdir().expect("tempdir");
    let path = temp.path().join("mcp.json");
    config.save_to_file(&path).unwrap();
    let reloaded = McpConfig::load_from_file(&path).unwrap();
    assert!(!reloaded.servers.get("off").unwrap().is_enabled());
}

#[test]
fn test_tool_def_deserialization() {
    let json = r#"{
            "name": "read_file",
            "description": "Read a file from disk",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": {"type": "string"}
                },
                "required": ["path"]
            }
        }"#;
    let tool: McpToolDef = serde_json::from_str(json).unwrap();
    assert_eq!(tool.name, "read_file");
    assert_eq!(tool.description, Some("Read a file from disk".to_string()));
}

#[test]
fn test_tool_call_result_text() {
    let json = r#"{
            "content": [{"type": "text", "text": "File contents here"}],
            "isError": false
        }"#;
    let result: ToolCallResult = serde_json::from_str(json).unwrap();
    assert!(!result.is_error);
    assert_eq!(result.content.len(), 1);
    match &result.content[0] {
        ContentBlock::Text { text, .. } => assert_eq!(text, "File contents here"),
        _ => panic!("Expected text block"),
    }
}

#[test]
fn test_tool_call_result_error() {
    let json = r#"{
            "content": [{"type": "text", "text": "File not found"}],
            "isError": true
        }"#;
    let result: ToolCallResult = serde_json::from_str(json).unwrap();
    assert!(result.is_error);
}

#[test]
fn test_initialize_result() {
    let json = r#"{
            "protocolVersion": "2024-11-05",
            "capabilities": {
                "tools": {"listChanged": true}
            },
            "serverInfo": {
                "name": "test-server",
                "version": "1.0.0"
            }
        }"#;
    let result: InitializeResult = serde_json::from_str(json).unwrap();
    assert_eq!(result.protocol_version, "2024-11-05");
    assert!(result.server_info.is_some());
}

#[test]
fn tool_result_tolerates_new_content_block_types() {
    let result: ToolCallResult = serde_json::from_value(serde_json::json!({
        "content": [
            {"type": "text", "text": "ok"},
            {"type": "resource_link", "uri": "file:///a.txt", "name": "a.txt"},
            {"type": "audio", "data": "AAAA", "mimeType": "audio/wav"}
        ]
    }))
    .expect("unknown block types must not fail the whole result");
    assert_eq!(
        crate::mcp::render_content(result.content, "session", "call"),
        "ok\n[Resource link: a.txt file:///a.txt]\n[Unsupported MCP content block omitted]"
    );
}

#[path = "protocol/environment_tests.rs"]
mod environment;

#[path = "protocol/precedence_tests.rs"]
mod precedence;

#[path = "protocol/import_tests.rs"]
mod imports;

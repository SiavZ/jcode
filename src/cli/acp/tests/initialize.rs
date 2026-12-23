// Purpose: Check initialize capabilities, fork options, MCP servers and request parameters.
// Invariants: No test starts an MCP server.
// Outbound module/file tree:
// src/cli/acp/tests/initialize.rs
// ├── external: std [test]
// └── src/cli/acp/tests.rs
use super::*;
use std::path::Path;

#[test]
fn json_rpc_parse_errors_use_standard_codes() {
    let (code, _) = JsonRpcMessage::parse("not json").unwrap_err();
    assert_eq!(code, JSONRPC_PARSE_ERROR);

    let (code, message) = JsonRpcMessage::parse(r#"{"method":"initialize"}"#).unwrap_err();
    assert_eq!(code, JSONRPC_INVALID_REQUEST);
    assert!(message.contains("jsonrpc"));
}

#[test]
fn initialize_standard_announces_only_opt_in_extensions() {
    let result = initialize_result(&json!({"protocolVersion": 1}), AcpProfile::Standard);
    assert_eq!(result["protocolVersion"], 1);
    let jcode = &result["agentCapabilities"]["_meta"]["jcode"];
    assert_eq!(
        jcode["extensions"],
        json!([
            "steer",
            "subagents",
            "background_tasks",
            "usage",
            "turns",
            "uncached_prompt_usage"
        ])
    );
    assert_eq!(result["agentCapabilities"]["loadSession"], true);
}

#[test]
fn initialize_advertises_session_fork() {
    let result = initialize_result(&json!({"protocolVersion": 1}), AcpProfile::Standard);
    assert!(
        result["agentCapabilities"]["sessionCapabilities"]["fork"].is_object(),
        "ACP clients fork a chat only when the capability is advertised"
    );
}

#[test]
fn fork_cwd_is_optional_but_must_be_absolute() {
    assert_eq!(optional_absolute_cwd(&json!({})).unwrap(), None);
    assert_eq!(optional_absolute_cwd(&json!({"cwd": "  "})).unwrap(), None);
    assert_eq!(
        optional_absolute_cwd(&json!({"cwd": "/work/tree"})).unwrap(),
        Some(PathBuf::from("/work/tree"))
    );
    assert!(
        optional_absolute_cwd(&json!({"cwd": "work/tree"}))
            .unwrap_err()
            .contains("must be absolute")
    );
}

#[test]
fn fork_rejects_unsupported_options_instead_of_ignoring_them() {
    assert!(validate_session_fork_params(&json!({"sessionId": "s"})).is_ok());
    assert!(
        validate_session_fork_params(
            &json!({"sessionId": "s", "cursorId": null, "mcpServers": []})
        )
        .is_ok()
    );
    assert!(
        validate_session_fork_params(&json!({"sessionId": "s", "cursorId": "cur_1"}))
            .unwrap_err()
            .contains("cursors")
    );
    // The fork runs the copy's mcpServers; their shape is checked by acp_mcp_servers.
    assert!(
        validate_session_fork_params(
            &json!({"sessionId": "s", "mcpServers": [{"name": "server"}]})
        )
        .is_ok()
    );
    assert!(
        acp_mcp_servers(&json!({"sessionId": "s", "mcpServers": "server"}))
            .unwrap_err()
            .contains("must be an array")
    );
}

#[test]
fn initialize_full_advertises_jcode_extension_meta() {
    let result = initialize_result(&json!({"protocolVersion": 1}), AcpProfile::Full);
    assert_eq!(
        result["agentCapabilities"]["_meta"]["jcode"]["profile"],
        "full"
    );
}

#[test]
fn acp_mcp_servers_become_claude_code_entries() {
    // T3 Code's stdio bridge entry shape.
    let servers = acp_mcp_servers(&json!({"mcpServers": [
        {
            "name": "t3-code",
            "command": "/Applications/T3 Code.app/Contents/MacOS/T3 Code",
            "args": ["/x/main.js", "acp-mcp-bridge"],
            "env": [
                {"name": "ELECTRON_RUN_AS_NODE", "value": "1"},
                {"name": "T3_ACP_MCP_AUTHORIZATION", "value": "Bearer secret"},
            ],
        },
        {
            "type": "http",
            "name": "web",
            "url": "https://example.test/mcp",
            "headers": [{"name": "Authorization", "value": "Bearer h"}],
        },
    ]}))
    .unwrap();
    assert_eq!(
        servers["t3-code"],
        json!({
            "type": "stdio",
            "command": "/Applications/T3 Code.app/Contents/MacOS/T3 Code",
            "args": ["/x/main.js", "acp-mcp-bridge"],
            "env": {"ELECTRON_RUN_AS_NODE": "1", "T3_ACP_MCP_AUTHORIZATION": "Bearer secret"},
        })
    );
    assert_eq!(
        servers["web"],
        json!({"type": "http", "url": "https://example.test/mcp", "headers": {"Authorization": "Bearer h"}})
    );
    assert!(
        acp_mcp_servers(&json!({"mcpServers": []}))
            .unwrap()
            .is_empty()
    );
    assert!(acp_mcp_servers(&json!({})).unwrap().is_empty());
}

#[test]
fn malformed_acp_mcp_servers_are_rejected_with_their_index() {
    for (servers, needle) in [
        (json!({"name": "fs"}), "command"),
        (json!({"command": "x"}), "name"),
        (json!({"name": "fs", "command": "x", "args": [1]}), "args"),
        (
            json!({"name": "fs", "command": "x", "env": [{"name": "A"}]}),
            "env",
        ),
        (
            json!({"type": "sse", "name": "s", "url": "http://x"}),
            "sse",
        ),
        (
            json!({"type": "http", "name": "h", "url": "file:///x"}),
            "url",
        ),
        (json!("fs"), "object"),
    ] {
        let err = acp_mcp_servers(&json!({"mcpServers": [servers]})).unwrap_err();
        assert!(err.starts_with("ACP mcpServers[0]:"), "{err}");
        assert!(err.contains(needle), "{err}");
    }
    let duplicate = json!({"mcpServers": [
        {"name": "a", "command": "x"},
        {"name": "a", "command": "y"},
    ]});
    assert!(
        acp_mcp_servers(&duplicate)
            .unwrap_err()
            .contains("duplicate")
    );
    assert!(acp_mcp_servers(&json!({"mcpServers": {}})).is_err());
}

#[test]
fn only_host_tool_env_is_forwarded() {
    assert!(is_host_tool_env_key("T3CODE_THREAD_ID"));
    assert!(is_host_tool_env_key("T3_ACP_MCP_ENTRYPOINT"));
    assert!(!is_host_tool_env_key("HOME"));
    assert!(!is_host_tool_env_key("T3"));
    assert!(!is_host_tool_env_key("OPENAI_API_KEY"));
}

#[test]
fn initialize_advertises_only_working_mcp_transports() {
    let result = initialize_result(&json!({}), AcpProfile::Standard);
    let mcp = &result["agentCapabilities"]["mcpCapabilities"];
    assert_eq!(mcp["http"], true);
    assert_eq!(mcp["sse"], false);
}

#[test]
fn compatibility_methods_accept_host_field_names_and_aliases() {
    assert_eq!(
        compatibility_option_value(
            &json!({"modelId": "deepseek-v4-flash"}),
            &["modelId", "model"],
            "session/set_model"
        )
        .unwrap(),
        "deepseek-v4-flash"
    );
    assert_eq!(
        compatibility_option_value(
            &json!({"reasoningEffort": "high"}),
            &["effort", "reasoningEffort"],
            "session/set_reasoning_effort"
        )
        .unwrap(),
        "high"
    );
    assert!(
        compatibility_option_value(
            &json!({"effort": ""}),
            &["effort", "reasoningEffort"],
            "session/set_reasoning_effort"
        )
        .unwrap_err()
        .contains("non-empty")
    );
}

#[test]
fn cwd_must_be_absolute() {
    let params = json!({"cwd": "relative"});
    assert!(cwd_from_params(&params).is_err());
    let params = json!({"cwd": "/tmp"});
    assert_eq!(cwd_from_params(&params).unwrap(), Path::new("/tmp"));
}

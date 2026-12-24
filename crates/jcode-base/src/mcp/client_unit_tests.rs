// Purpose: Exercise child environment filtering, paging loops, initialization failure and working directories.
// Invariants: Only explicit overrides restore filtered variables and missing directories fall back to inherited cwd.
// Outbound module/file tree:
// crates/jcode-base/src/mcp/client_unit_tests.rs
// ├── crates/jcode-base/src/mcp/child_env.rs
// ├── crates/jcode-base/src/mcp/client.rs
// ├── crates/jcode-base/src/mcp/client/stdio.rs
// ├── crates/jcode-base/src/mcp/protocol.rs
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-base/src/mcp/client_unit_tests.rs
// └── crates/jcode-base/src/mcp/client.rs
use super::{McpClient, is_sensitive_inherited_env_key, mcp_child_env};
use crate::mcp::protocol::McpServerConfig;
use std::collections::HashMap;

#[test]
fn background_connect_env_cannot_open_browser() {
    let mut env: HashMap<String, String> = [
        ("DISPLAY", ":0"),
        ("WAYLAND_DISPLAY", "wayland-1"),
        ("PATH", "/usr/bin"),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect();
    super::suppress_browser_launch(&mut env, &HashMap::new());
    assert!(!env.contains_key("DISPLAY"));
    assert!(!env.contains_key("WAYLAND_DISPLAY"));
    assert_eq!(env.get("BROWSER").map(String::as_str), Some("true"));
    assert_eq!(env.get("PATH").map(String::as_str), Some("/usr/bin"));

    let explicit: HashMap<String, String> = [("DISPLAY".to_string(), ":1".to_string())]
        .into_iter()
        .collect();
    let mut env = explicit.clone();
    super::suppress_browser_launch(&mut env, &explicit);
    assert_eq!(env.get("DISPLAY").map(String::as_str), Some(":1"));
}

#[test]
fn inherited_mcp_env_scrubs_provider_credentials() {
    for key in [
        "ANTHROPIC_API_KEY",
        "openai_api_key",
        "CURSOR_ACCESS_TOKEN",
        "JCODE_SERVERLESS_GRANT",
        "JCODE_SERVERLESS_VAULT_KEYS",
        "AWS_SECRET_ACCESS_KEY",
        "AWS_SESSION_TOKEN",
        "GOOGLE_APPLICATION_CREDENTIALS",
    ] {
        assert!(is_sensitive_inherited_env_key(key), "must scrub {key}");
    }
    for key in ["PATH", "HOME", "RUST_LOG", "JCODE_OPENROUTER_API_KEY_NAME"] {
        assert!(!is_sensitive_inherited_env_key(key), "must preserve {key}");
    }
}

#[test]
fn explicit_mcp_env_can_opt_a_credential_back_in() {
    let inherited = HashMap::from([
        ("PATH".to_string(), "/bin".to_string()),
        ("ANTHROPIC_API_KEY".to_string(), "daemon-secret".to_string()),
    ]);
    let explicit = HashMap::from([(
        "ANTHROPIC_API_KEY".to_string(),
        "server-specific-secret".to_string(),
    )]);

    let env = mcp_child_env(inherited, &explicit);
    assert_eq!(env.get("PATH").map(String::as_str), Some("/bin"));
    assert_eq!(
        env.get("ANTHROPIC_API_KEY").map(String::as_str),
        Some("server-specific-secret")
    );
}

/// A minimal fake stdio MCP server (shell script) that reports its own
/// process cwd as the serverInfo name.
pub(super) fn fake_server_config() -> McpServerConfig {
    let script = r#"
while IFS= read -r line; do
  case "$line" in
    *'"initialize"'*)
      printf '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2024-11-05","capabilities":{},"serverInfo":{"name":"%s","version":"0"}}}\n' "$PWD"
      ;;
    *'"tools/list"'*)
      printf '{"jsonrpc":"2.0","id":2,"result":{"tools":[]}}\n'
      ;;
  esac
done
"#;
    McpServerConfig {
        command: "/bin/sh".to_string(),
        args: vec!["-c".to_string(), script.to_string()],
        env: Default::default(),
        shared: false,
        transport: None,
        url: None,
        headers: std::collections::HashMap::new(),
        enabled: None,
        disabled: None,
        timeout_secs: None,
        oauth: None,
    }
}

#[tokio::test]
async fn tools_list_paging_rejects_a_repeated_cursor() {
    // Every tools/list page says there is a next page with cursor "a".
    let script = r#"
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *'"initialize"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":"2024-11-05","capabilities":{},"instructions":"Use me well","serverInfo":{"name":"pager","version":"0"}}}\n' "$id"
      ;;
    *'"tools/list"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"tools":[],"nextCursor":"a"}}\n' "$id"
      ;;
  esac
done
"#;
    let config = McpServerConfig {
        args: vec!["-c".to_string(), script.to_string()],
        ..fake_server_config()
    };
    let error = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        McpClient::connect("pager".to_string(), &config),
    )
    .await
    .expect("a cycling cursor must not hang connect")
    .err()
    .expect("a partial catalog must not become connected");
    assert!(format!("{error:#}").contains("repeated a cursor"));
}

#[tokio::test]
async fn connect_fails_fast_when_server_exits_before_initialize() {
    // A server that prints to stderr and exits before answering
    // `initialize` must fail connect promptly, even with a huge
    // `timeout_secs` (previously the pending request waited it out).
    let config = McpServerConfig {
        command: "/bin/sh".to_string(),
        args: vec!["-c".to_string(), "echo boom >&2; exit 1".to_string()],
        timeout_secs: Some(86_400),
        ..fake_server_config()
    };
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        McpClient::connect("dead".to_string(), &config),
    )
    .await
    .expect("connect must not hang on a server that exited");
    let err = format!("{:#}", result.err().expect("connect must fail"));
    assert!(err.contains("exited"), "unexpected error: {err}");
}

#[tokio::test]
async fn shutdown_does_not_wait_for_a_server_that_stopped_reading() {
    let mut config = fake_server_config();
    config.args[1] =
        config.args[1].replace("\"tools\":[]}}\\n'", "\"tools\":[]}}\\n'; exec sleep 60");
    assert!(config.args[1].contains("exec sleep"));
    let mut client = McpClient::connect("stuck".to_string(), &config)
        .await
        .expect("connect");
    // Larger than a pipe buffer, so the writer blocks and the queue fills up.
    let message = "x".repeat(1 << 18);
    while let Ok(sent) = tokio::time::timeout(
        std::time::Duration::from_millis(200),
        client.handle.writer_tx.send(message.clone()),
    )
    .await
    {
        sent.expect("server is still running");
    }

    tokio::time::timeout(std::time::Duration::from_secs(10), client.shutdown())
        .await
        .expect("shutdown must not wait for queue space");
}

#[tokio::test]
async fn connect_in_dir_sets_subprocess_cwd() {
    // Issue #557: owned MCP servers must run in the session project dir.
    let dir = tempfile::tempdir().expect("tempdir");
    let expected = dir.path().canonicalize().expect("canonicalize");

    let client = McpClient::connect_in_dir(
        "cwd-test".to_string(),
        &fake_server_config(),
        Some(dir.path()),
    )
    .await
    .expect("connect");

    let reported = client.server_info().expect("server info").name;
    assert_eq!(
        std::path::Path::new(&reported)
            .canonicalize()
            .expect("canonicalize reported"),
        expected
    );
}

#[tokio::test]
async fn connect_in_dir_missing_dir_falls_back_to_inherited_cwd() {
    let client = McpClient::connect_in_dir(
        "cwd-fallback-test".to_string(),
        &fake_server_config(),
        Some(std::path::Path::new("/nonexistent/jcode-557")),
    )
    .await
    .expect("connect should fall back to inherited cwd");

    let reported = client.server_info().expect("server info").name;
    assert!(!reported.is_empty());
}

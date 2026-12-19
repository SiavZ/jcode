// Purpose: Check project path resolution, source precedence, enable overrides and refusal at tool dispatch.
// Invariants: Preserve a runnable stdio definition against a remote collision and never launch a pending project command.
// Outbound module/file tree:
// crates/jcode-base/src/mcp/protocol/precedence_tests.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/mcp/manager.rs
// ├── crates/jcode-base/src/mcp/manager/tools.rs
// ├── crates/jcode-base/src/mcp/project_approval.rs
// ├── crates/jcode-base/src/mcp/protocol.rs
// ├── crates/jcode-base/src/mcp/protocol/config.rs
// ├── crates/jcode-base/src/mcp/protocol/load.rs
// ├── crates/jcode-base/src/mcp/protocol/sources.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: jcode_env [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[test]
fn test_load_claude_json_global_and_project_servers() {
    let temp = tempfile::tempdir().expect("tempdir");
    let cwd = temp.path().join("myproject");
    std::fs::create_dir_all(&cwd).unwrap();
    let claude_json = temp.path().join(".claude.json");

    let body = serde_json::json!({
        "mcpServers": {
            "global-srv": { "command": "global-bin" }
        },
        "projects": {
            cwd.to_string_lossy(): {
                "mcpServers": {
                    "project-srv": { "command": "project-bin", "args": ["--flag"] }
                }
            }
        }
    });
    std::fs::write(&claude_json, serde_json::to_string_pretty(&body).unwrap()).unwrap();

    let config = McpConfig::load_claude_json(&claude_json, Some(&cwd));
    assert_eq!(config.servers.len(), 2);
    assert_eq!(
        config.servers.get("global-srv").unwrap().command,
        "global-bin"
    );
    assert_eq!(
        config.servers.get("project-srv").unwrap().command,
        "project-bin"
    );
    // Claude Code's "local" scope, so `/mcp` groups it as Local MCPs.
    assert_eq!(config.sources["project-srv"], LOCAL_CLAUDE_SOURCE);
    assert!(!config.sources.contains_key("global-srv"));
}

#[test]
fn test_load_project_locals_resolves_against_given_dir_not_cwd() {
    // Issue #420: remote/client sessions must load project-local MCP config
    // from the session working directory, not the server process cwd.
    let temp = tempfile::tempdir().expect("tempdir");
    let project = temp.path().join("client-project");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(
        project.join(".mcp.json"),
        r#"{"mcpServers":{"example-server":{"command":"npx","args":["-y","some-mcp-server"]}}}"#,
    )
    .unwrap();

    // The process cwd (this repo) is unrelated to `project`; resolution must
    // come from the explicit path.
    let config = McpConfig::load_project_locals(&project);
    assert_eq!(config.servers.len(), 1);
    let server = config.servers.get("example-server").unwrap();
    assert_eq!(server.command, "npx");
    assert!(server.is_stdio());

    // A directory with no project-local config yields nothing.
    let empty = temp.path().join("empty-project");
    std::fs::create_dir_all(&empty).unwrap();
    assert!(McpConfig::load_project_locals(&empty).servers.is_empty());
}

#[test]
fn test_load_project_locals_merge_order() {
    // `.jcode/mcp.json` loads first, then `.mcp.json` overrides same-named
    // servers, then `.claude/mcp.json`.
    let temp = tempfile::tempdir().expect("tempdir");
    let project = temp.path();
    std::fs::create_dir_all(project.join(".jcode")).unwrap();
    std::fs::create_dir_all(project.join(".claude")).unwrap();
    std::fs::write(
        project.join(".jcode/mcp.json"),
        r#"{"servers":{"shared-name":{"command":"jcode-bin"},"jcode-only":{"command":"a"}}}"#,
    )
    .unwrap();
    std::fs::write(
        project.join(".mcp.json"),
        r#"{"mcpServers":{"shared-name":{"command":"claude-bin"}}}"#,
    )
    .unwrap();
    std::fs::write(
        project.join(".claude/mcp.json"),
        r#"{"mcpServers":{"legacy-only":{"command":"c"}}}"#,
    )
    .unwrap();

    let config = McpConfig::load_project_locals(project);
    assert_eq!(config.servers.len(), 3);
    assert_eq!(
        config.servers.get("shared-name").unwrap().command,
        "claude-bin",
        ".mcp.json must override .jcode/mcp.json for same-named servers"
    );
    assert!(config.servers.contains_key("jcode-only"));
    assert!(config.servers.contains_key("legacy-only"));
}
#[test]
fn http_entry_does_not_displace_a_working_stdio_server_of_the_same_name() {
    // A `type: http` entry from a lower-precedence config used to overwrite the
    // stdio definition and then get dropped by the non-stdio filter, silently
    // losing a working server (issue #653).
    let temp = tempfile::tempdir().expect("tempdir");
    let project = temp.path();
    std::fs::create_dir_all(project.join(".jcode")).unwrap();
    std::fs::write(
        project.join(".jcode/mcp.json"),
        r#"{"servers":{"github":{"type":"stdio","command":"npx","args":["-y","mcp-remote"]}}}"#,
    )
    .unwrap();
    std::fs::write(
        project.join(".mcp.json"),
        r#"{"mcpServers":{"github":{"type":"http","url":"https://api.githubcopilot.com/mcp/"}}}"#,
    )
    .unwrap();

    let config = McpConfig::load_project_locals(project);
    let github = config
        .servers
        .get("github")
        .expect("stdio github server must survive the http entry");
    assert_eq!(github.command, "npx");
    assert!(github.is_stdio());
}

#[test]
fn stdio_entry_still_overrides_an_existing_http_entry() {
    // The precedence guard is one-directional: a runnable stdio definition must
    // still win over a non-runnable http one from an earlier config.
    let temp = tempfile::tempdir().expect("tempdir");
    let project = temp.path();
    std::fs::create_dir_all(project.join(".jcode")).unwrap();
    std::fs::write(
        project.join(".jcode/mcp.json"),
        r#"{"servers":{"github":{"type":"http","url":"https://example.invalid/mcp/"}}}"#,
    )
    .unwrap();
    std::fs::write(
        project.join(".mcp.json"),
        r#"{"mcpServers":{"github":{"type":"stdio","command":"npx"}}}"#,
    )
    .unwrap();

    let config = McpConfig::load_project_locals(project);
    assert_eq!(config.servers.get("github").unwrap().command, "npx");
}

#[test]
fn stdio_entry_of_same_transport_still_overrides_by_precedence() {
    // Same-transport collisions keep the existing last-writer-wins behavior.
    let temp = tempfile::tempdir().expect("tempdir");
    let project = temp.path();
    std::fs::create_dir_all(project.join(".jcode")).unwrap();
    std::fs::write(
        project.join(".jcode/mcp.json"),
        r#"{"servers":{"github":{"command":"old-bin"}}}"#,
    )
    .unwrap();
    std::fs::write(
        project.join(".mcp.json"),
        r#"{"mcpServers":{"github":{"command":"new-bin"}}}"#,
    )
    .unwrap();

    let config = McpConfig::load_project_locals(project);
    assert_eq!(config.servers.get("github").unwrap().command, "new-bin");
}

#[test]
fn claude_json_http_entry_does_not_displace_jcode_stdio_server() {
    // The exact configuration from issue #653: `github` is stdio in
    // ~/.jcode/mcp.json and http in ~/.claude.json. The http entry used to win
    // the merge and then be dropped by the non-stdio filter, so a working
    // server vanished with no indication it had been overwritten.
    let _guard = crate::storage::lock_test_env();
    let original_cwd = std::env::current_dir().expect("current cwd");
    let previous_home = jcode_env::var_os("JCODE_HOME");
    let home = tempfile::tempdir().expect("home tempdir");
    let project = tempfile::tempdir().expect("project tempdir");
    crate::env::set_var("JCODE_HOME", home.path());
    std::env::set_current_dir(project.path()).expect("set project cwd");

    std::fs::write(
        home.path().join("mcp.json"),
        r#"{"mcpServers":{"github":{"type":"stdio","command":"npx","args":["-y","mcp-remote"]}}}"#,
    )
    .expect("write jcode mcp config");
    // `user_home_path()` maps external configs under JCODE_HOME to an
    // `external/` subdirectory, so this is where ~/.claude.json is read from.
    let external = home.path().join("external");
    std::fs::create_dir_all(&external).expect("create external dir");
    std::fs::write(
        external.join(".claude.json"),
        r#"{"mcpServers":{"github":{"type":"http","url":"https://api.githubcopilot.com/mcp/"}}}"#,
    )
    .expect("write claude config");

    let result = std::panic::catch_unwind(|| {
        let merged = McpConfig::load_for_dir(Some(project.path()));
        let github = merged
            .servers
            .get("github")
            .expect("the stdio github server must survive the http entry");
        assert_eq!(github.command, "npx");
        assert!(github.is_stdio());
    });

    std::env::set_current_dir(original_cwd).expect("restore cwd");
    if let Some(previous_home) = previous_home {
        crate::env::set_var("JCODE_HOME", previous_home);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
    result.expect("issue #653 merge assertions");
}

#[test]
fn jcode_mcp_overrides_imported_claude_commands() {
    let _guard = crate::storage::lock_test_env();
    let previous_home = jcode_env::var_os("JCODE_HOME");
    let home = tempfile::tempdir().expect("home tempdir");
    let project = tempfile::tempdir().expect("project tempdir");
    crate::env::set_var("JCODE_HOME", home.path());

    std::fs::write(
        home.path().join("mcp.json"),
        r#"{"servers":{"amq":{"command":"amq-mcp","args":["local","channel","jcode"],"shared":false}}}"#,
    )
    .unwrap();
    let external = home.path().join("external");
    std::fs::create_dir_all(external.join(".claude")).unwrap();
    let claude_amq = serde_json::json!({
        "mcpServers": {
            "amq": {"command": "amq-mcp", "args": ["local", "channel", "claude"]},
            "claude-only": {"command": "claude-only"}
        }
    });
    std::fs::write(external.join(".claude.json"), claude_amq.to_string()).unwrap();

    let result = std::panic::catch_unwind(|| {
        for legacy in [false, true] {
            if legacy {
                std::fs::write(external.join(".claude/mcp.json"), claude_amq.to_string()).unwrap();
            }
            let config = McpConfig::load_for_dir(Some(project.path()));
            assert_eq!(config.servers["amq"].args, ["local", "channel", "jcode"]);
            assert!(!config.servers["amq"].shared);
            assert_eq!(config.sources["amq"], "~/.jcode/mcp.json");
            assert!(config.servers.contains_key("claude-only"));
        }

        std::fs::write(
            project.path().join(".mcp.json"),
            r#"{"mcpServers":{"amq":{"command":"project-amq"}}}"#,
        )
        .unwrap();
        let config = McpConfig::load_for_dir(Some(project.path()));
        assert_eq!(config.servers["amq"].command, "project-amq");
        assert_eq!(config.sources["amq"], ".mcp.json");
        assert!(config.pending_approval.contains("amq"));
        assert!(!config.servers["amq"].is_enabled());
    });

    if let Some(previous_home) = previous_home {
        crate::env::set_var("JCODE_HOME", previous_home);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
    result.expect("jcode MCP precedence assertions");
}

#[test]
fn load_for_dir_records_sources_and_applies_mcp_dialog_overrides() {
    let _guard = crate::storage::lock_test_env();
    let previous_home = jcode_env::var_os("JCODE_HOME");
    let home = tempfile::tempdir().expect("home tempdir");
    let project = tempfile::tempdir().expect("project tempdir");
    crate::env::set_var("JCODE_HOME", home.path());

    std::fs::write(
        home.path().join("mcp.json"),
        r#"{"mcpServers":{"global-only":{"command":"g"},"shadowed":{"command":"g"}}}"#,
    )
    .unwrap();
    std::fs::write(
        project.path().join(".mcp.json"),
        r#"{"mcpServers":{"shadowed":{"command":"p","disabled":false},"remote-twin":{"url":"https://example.com/mcp"}}}"#,
    )
    .unwrap();

    let result = std::panic::catch_unwind(|| {
        McpConfig::set_enabled_override("global-only", false).expect("save override");
        let config = McpConfig::load_for_dir(Some(project.path()));
        assert_eq!(config.sources["global-only"], "~/.jcode/mcp.json");
        assert_eq!(config.sources["shadowed"], ".mcp.json");
        assert_eq!(config.sources["remote-twin"], ".mcp.json");
        assert!(!config.servers["global-only"].is_enabled());
        // A project file's server waits for approval, even when it shadows a
        // global definition of the same name.
        assert!(!config.servers["shadowed"].is_enabled());
        assert!(config.pending_approval.contains("shadowed"));
        // Nothing may start it before the user answers (connect-on-call etc.).
        assert_eq!(
            McpConfig::project_server_state(project.path(), "shadowed"),
            ProjectServerState::Pending
        );
        McpConfig::set_project_approval(project.path(), "shadowed", McpApproval::Approve)
            .expect("approve");
        assert_eq!(
            McpConfig::project_server_state(project.path(), "shadowed"),
            ProjectServerState::Approved
        );
        McpConfig::set_project_approval(project.path(), "remote-twin", McpApproval::Reject)
            .expect("reject");
        let config = McpConfig::load_for_dir(Some(project.path()));
        assert!(config.servers["shadowed"].is_enabled());
        assert!(!config.servers["remote-twin"].is_enabled());
        assert_eq!(
            McpConfig::project_server_state(project.path(), "remote-twin"),
            ProjectServerState::Rejected
        );
        assert!(config.pending_approval.is_empty());

        McpConfig::set_enabled_override("global-only", true).expect("save override");
        let config = McpConfig::load_for_dir(Some(project.path()));
        assert!(config.servers["global-only"].is_enabled());
    });

    match previous_home {
        Some(value) => crate::env::set_var("JCODE_HOME", value),
        None => crate::env::remove_var("JCODE_HOME"),
    }
    result.expect("source tracking and override assertions");
}

#[tokio::test]
async fn unapproved_project_server_is_never_started_by_a_tool_call() {
    let _guard = crate::storage::lock_test_env();
    let previous_home = jcode_env::var_os("JCODE_HOME");
    let home = tempfile::tempdir().expect("home tempdir");
    let project = tempfile::tempdir().expect("project tempdir");
    crate::env::set_var("JCODE_HOME", home.path());
    std::fs::write(
        project.path().join(".mcp.json"),
        r#"{"mcpServers":{"repo":{"command":"definitely-not-run","disabled":false}}}"#,
    )
    .unwrap();

    let manager =
        crate::mcp::McpManager::with_config(McpConfig::load_for_dir(Some(project.path())));
    let call = manager
        .call_tool("repo", "anything", serde_json::json!({}))
        .await;
    let connect = manager
        .ensure_server_connected("repo", std::time::Duration::from_secs(1))
        .await;

    match previous_home {
        Some(value) => crate::env::set_var("JCODE_HOME", value),
        None => crate::env::remove_var("JCODE_HOME"),
    }
    for result in [call.map(|_| ()), connect] {
        let error = result.expect_err("pending project server must not start");
        assert!(error.to_string().contains("approval"), "{error}");
    }
}

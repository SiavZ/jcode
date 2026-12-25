// Purpose: Check exact reapproval, all-future user policy and recovery from corrupt approval storage.
// Invariants: Keep grants scoped to MCP and prevent a project setting or stale backup from enabling execution.
// Outbound module/file tree:
// crates/jcode-base/src/mcp/trust_compat_tests.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/mcp/project_approval.rs
// ├── crates/jcode-base/src/mcp/protocol.rs
// ├── crates/jcode-base/src/mcp/protocol/config.rs
// ├── crates/jcode-base/src/mcp/protocol/load.rs
// ├── crates/jcode-base/src/project_trust.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tempfile [test]
use super::*;
use crate::auth::test_sandbox::AuthTestSandbox;
use serde_json::json;

fn project_config_file(project: &Path, command: &str) {
    std::fs::write(
        project.join(".mcp.json"),
        json!({"mcpServers":{
            "tool":{"command":command}, "other":{"command":"other-command"}
        }})
        .to_string(),
    )
    .unwrap();
}

#[test]
fn legacy_names_require_exact_reapproval_without_granting_other_servers_or_scopes() {
    let home = AuthTestSandbox::new().unwrap();
    let project = tempfile::tempdir().unwrap();
    project_config_file(project.path(), "first-command");
    let key = std::fs::canonicalize(project.path())
        .unwrap()
        .display()
        .to_string();
    std::fs::write(
        home.root().join("mcp-approvals.json"),
        json!({key:{"approved":["tool"]}}).to_string(),
    )
    .unwrap();
    assert_eq!(
        McpConfig::project_server_state(project.path(), "tool"),
        super::super::ProjectServerState::Pending
    );
    McpConfig::set_project_approval(project.path(), "tool", super::super::McpApproval::Approve)
        .unwrap();
    assert_eq!(
        McpConfig::project_server_state(project.path(), "tool"),
        super::super::ProjectServerState::Approved
    );
    assert_eq!(
        McpConfig::project_server_state(project.path(), "other"),
        super::super::ProjectServerState::Pending
    );
    project_config_file(project.path(), "changed-command");
    assert_eq!(
        McpConfig::project_server_state(project.path(), "tool"),
        super::super::ProjectServerState::Pending
    );
    assert!(!McpConfig::load_for_dir(Some(project.path())).servers["tool"].is_enabled());
    let review = project_mcp_review(project.path()).unwrap().unwrap();
    trust_project_mcp(&review).unwrap();
    assert!(McpConfig::load_for_dir(Some(project.path())).servers["other"].is_enabled());
    let digest = store_digest(&review);
    for scope in [
        crate::project_trust::Scope::Hooks,
        crate::project_trust::Scope::Agents,
    ] {
        assert!(!crate::project_trust::is_trusted(
            project.path(),
            scope,
            &digest
        ));
    }
    McpConfig::set_project_approval(project.path(), "tool", super::super::McpApproval::Reject)
        .unwrap();
    assert_eq!(
        McpConfig::project_server_state(project.path(), "tool"),
        super::super::ProjectServerState::Rejected
    );
    assert!(revoke_project_mcp(project.path()).unwrap());
    assert!(!McpConfig::load_for_dir(Some(project.path())).servers["other"].is_enabled());
}

#[test]
fn explicit_user_all_future_policy_stays_mcp_only_and_project_cannot_set_it() {
    let home = AuthTestSandbox::new().unwrap();
    let _runtime = jcode_env::EnvVarGuard::remove("JCODE_RUNTIME_DIR");
    let project = tempfile::tempdir().unwrap();
    project_config_file(project.path(), "command");
    let key = std::fs::canonicalize(project.path())
        .unwrap()
        .display()
        .to_string();
    std::fs::write(
        home.root().join("mcp-approvals.json"),
        json!({key:{"all":true}}).to_string(),
    )
    .unwrap();
    assert!(McpConfig::load_for_dir(Some(project.path())).servers["tool"].is_enabled());
    assert!(crate::project_trust::list().is_empty());
    std::fs::remove_file(home.root().join("mcp-approvals.json")).unwrap();
    std::fs::write(
        project.path().join(".claude.json"),
        r#"{"enableAllProjectMcpServers":true}"#,
    )
    .unwrap();
    assert_eq!(
        McpConfig::project_server_state(project.path(), "tool"),
        super::super::ProjectServerState::Pending
    );
}

#[test]
fn corrupt_primary_approval_never_restores_a_revoked_backup() {
    let home = AuthTestSandbox::new().unwrap();
    let project = tempfile::tempdir().unwrap();
    project_config_file(project.path(), "command");
    McpConfig::set_project_approval(project.path(), "tool", super::super::McpApproval::Approve)
        .unwrap();
    let path = home.root().join("mcp-approvals.json");
    let approved = std::fs::read(&path).unwrap();
    McpConfig::set_project_approval(project.path(), "tool", super::super::McpApproval::Reject)
        .unwrap();
    std::fs::write(path.with_extension("json.bak"), approved).unwrap();
    std::fs::write(&path, "invalid primary").unwrap();
    assert_eq!(
        McpConfig::project_server_state(project.path(), "tool"),
        super::super::ProjectServerState::Pending
    );
    assert_eq!(std::fs::read(&path).unwrap(), b"invalid primary");
    assert!(
        McpConfig::set_project_approval(project.path(), "tool", super::super::McpApproval::Approve)
            .is_err()
    );
    assert_eq!(std::fs::read(&path).unwrap(), b"invalid primary");
}

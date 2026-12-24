// Purpose: Store per-project approval decisions and combine them with user policy and scoped trust.
// Invariants: Explicit rejections win. Lock edits and read only the primary file so revoked grants cannot return from backup.
// Outbound module/file tree:
// crates/jcode-base/src/mcp/project_approval.rs
// ├── crates/jcode-base/src/auth/account_store.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/mcp/protocol.rs
// ├── crates/jcode-base/src/mcp/protocol/config.rs
// ├── crates/jcode-base/src/mcp/trust.rs
// ├── crates/jcode-base/src/project_trust.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/mcp/project_approval.rs
// ├── crates/jcode-base/src/mcp/channel_project_tests.rs
// ├── crates/jcode-base/src/mcp/client/channel.rs
// ├── crates/jcode-base/src/mcp/manager.rs
// ├── crates/jcode-base/src/mcp/mod.rs
// ├── crates/jcode-base/src/mcp/plugin_config_tests.rs
// ├── crates/jcode-base/src/mcp/protocol/load.rs
// ├── crates/jcode-base/src/mcp/protocol/precedence_tests.rs
// ├── crates/jcode-base/src/mcp/remote/reconnect_tests.rs
// ├── crates/jcode-base/src/mcp/trust.rs
// ├── crates/jcode-base/src/mcp/trust_compat_tests.rs
// └── crates/jcode-base/src/mcp/trust_tests.rs
use super::*;
use serde_json::Value;

impl McpConfig {
    /// Approvals live in `~/.jcode/mcp-approvals.json`, keyed by project path,
    /// never inside the project: a repository must not be able to approve its
    /// own servers (jcode has no folder-trust prompt to lean on).
    fn approvals_path() -> Option<std::path::PathBuf> {
        match crate::storage::jcode_dir() {
            Ok(dir) => Some(dir.join("mcp-approvals.json")),
            Err(error) => {
                crate::logging::warn(&format!("MCP approvals directory is unavailable: {error}"));
                None
            }
        }
    }

    fn project_key(project_root: &std::path::Path) -> String {
        std::fs::canonicalize(project_root)
            .unwrap_or_else(|_| project_root.to_path_buf())
            .display()
            .to_string()
    }

    fn all_project_approvals()
    -> anyhow::Result<std::collections::BTreeMap<String, ProjectMcpApprovals>> {
        let Some(path) = Self::approvals_path() else {
            return Ok(Default::default());
        };
        match std::fs::read(&path) {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Default::default()),
            Err(error) => Err(error.into()),
        }
    }

    pub fn project_approvals(project_root: &std::path::Path) -> ProjectMcpApprovals {
        match Self::all_project_approvals() {
            Ok(mut all) => all
                .remove(&Self::project_key(project_root))
                .unwrap_or_else(ProjectMcpApprovals::default),
            Err(error) => {
                crate::logging::warn(&format!(
                    "MCP approvals could not be read; nothing is approved: {error}"
                ));
                ProjectMcpApprovals::default()
            }
        }
    }

    /// Record an answer to the approval prompt for `name` in this project.
    pub fn set_project_approval(
        project_root: &std::path::Path,
        name: &str,
        approval: McpApproval,
    ) -> anyhow::Result<()> {
        let path = Self::approvals_path()
            .ok_or_else(|| anyhow::anyhow!("jcode home directory is unavailable"))?;
        let _lock = crate::auth::account_store::lock_home_store("mcp-approvals.json")?;
        // Read only the primary file; a backup could resurrect a revoked grant.
        let mut all = Self::all_project_approvals()?;
        let entry = all.entry(Self::project_key(project_root)).or_default();
        entry.approved.retain(|server| server != name);
        entry.rejected.retain(|server| server != name);
        entry.fingerprints.remove(name);
        if approval != McpApproval::Reject
            && let Some(digest) = super::trust::server_fingerprint(project_root, name)
        {
            entry.fingerprints.insert(name.to_owned(), digest);
        }
        match approval {
            McpApproval::Approve => entry.approved.push(name.to_string()),
            McpApproval::ApproveAll => {
                entry.approved.push(name.to_string());
                entry.all = true;
            }
            McpApproval::Reject => entry.rejected.push(name.to_string()),
        }
        crate::storage::write_json(&path, &all)
    }

    /// The approval state of project-file server `name`, read fresh from disk.
    pub fn project_server_state(project_root: &std::path::Path, name: &str) -> ProjectServerState {
        let approvals = Self::project_approvals(project_root);
        if approvals.rejected.iter().any(|server| server == name) {
            ProjectServerState::Rejected
        } else if approvals.all
            || Self::user_enables_all_project_servers()
            || (approvals.approved.iter().any(|server| server == name)
                && super::trust::project_config(project_root)
                    .servers
                    .get(name)
                    .is_some_and(|config| {
                        !config.is_stdio()
                            || approvals.fingerprints.get(name).is_some_and(|digest| {
                                super::trust::server_fingerprint(project_root, name).as_ref()
                                    == Some(digest)
                            })
                    }))
            || (super::trust::project_config(project_root)
                .servers
                .get(name)
                .is_some_and(|config| config.is_stdio())
                && super::trust::project_snapshot_trusted(project_root))
        {
            ProjectServerState::Approved
        } else {
            ProjectServerState::Pending
        }
    }

    /// Why a project-file server in `state` may not start, if it may not.
    pub fn project_server_refusal(state: ProjectServerState, name: &str) -> Option<String> {
        match state {
            ProjectServerState::Approved => None,
            ProjectServerState::Rejected => Some(format!(
                "MCP server '{name}' was turned down for this project; the user can enable it in /mcp"
            )),
            ProjectServerState::Pending => Some(format!(
                "MCP server '{name}' comes from this project's config and waits for the user's approval in /mcp"
            )),
        }
    }

    /// Claude Code's user-level `enableAllProjectMcpServers` setting. Only the
    /// user's own `~/.claude/settings.json` counts, never a project's files.
    pub(super) fn user_enables_all_project_servers() -> bool {
        let path = match crate::storage::user_home_path(".claude/settings.json") {
            Ok(path) => path,
            Err(error) => {
                crate::logging::debug(&format!(
                    "Claude user settings path is unavailable: {error}"
                ));
                return false;
            }
        };
        let raw = match std::fs::read_to_string(path) {
            Ok(raw) => raw,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return false,
            Err(error) => {
                crate::logging::warn(&format!(
                    "Claude user MCP policy could not be read: {error}"
                ));
                return false;
            }
        };
        match serde_json::from_str::<Value>(&raw) {
            Ok(settings) => settings
                .get("enableAllProjectMcpServers")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            Err(error) => {
                crate::logging::warn(&format!("Claude user MCP policy is malformed: {error}"));
                false
            }
        }
    }

    pub(super) fn revoke_project_approvals(project_root: &std::path::Path) -> anyhow::Result<bool> {
        let _lock = crate::auth::account_store::lock_home_store("mcp-approvals.json")?;
        let mut all = Self::all_project_approvals()?;
        let entry = all.entry(Self::project_key(project_root)).or_default();
        let removed = entry.all || !entry.approved.is_empty();
        entry.all = false;
        entry.approved.clear();
        entry.fingerprints.clear();
        for name in super::trust::project_config(project_root).servers.keys() {
            if !entry.rejected.contains(name) {
                entry.rejected.push(name.clone());
            }
        }
        crate::storage::write_json(
            &Self::approvals_path()
                .ok_or_else(|| anyhow::anyhow!("jcode home directory is unavailable"))?,
            &all,
        )?;
        Ok(removed)
    }
}

pub fn revoke_project_mcp(project_root: &std::path::Path) -> anyhow::Result<bool> {
    let removed =
        crate::project_trust::revoke(project_root, Some(crate::project_trust::Scope::Mcp))?;
    // Existing explicit per-server grants are another MCP-only authority.
    let legacy = McpConfig::revoke_project_approvals(project_root)?;
    Ok(removed || legacy)
}

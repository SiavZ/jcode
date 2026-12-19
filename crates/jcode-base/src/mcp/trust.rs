// Purpose: Build and review the exact expanded project command snapshot and its individual server fingerprints.
// Invariants: Filter scoped trust to stdio commands, keep the MCP scope independent and redact secrets in terminal review.
// Outbound module/file tree:
// crates/jcode-base/src/mcp/trust.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/mcp/plugin_source.rs
// ├── crates/jcode-base/src/mcp/project_approval.rs
// ├── crates/jcode-base/src/mcp/protocol.rs
// ├── crates/jcode-base/src/mcp/protocol/config.rs
// ├── crates/jcode-base/src/mcp/protocol/sources.rs
// ├── crates/jcode-base/src/mcp/trust_compat_tests.rs
// ├── crates/jcode-base/src/mcp/trust_tests.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/project_trust.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/mcp/trust.rs
// ├── crates/jcode-base/src/mcp/mod.rs
// ├── crates/jcode-base/src/mcp/project_approval.rs
// ├── crates/jcode-base/src/mcp/protocol/load.rs
// └── crates/jcode-base/src/mcp/trust_tests.rs
use anyhow::Result;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::McpConfig;

#[derive(Clone, PartialEq, Eq)]
pub struct ProjectMcpServerReview {
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct ProjectMcpReview {
    pub project_root: PathBuf,
    pub fingerprint: String,
    pub servers: Vec<ProjectMcpServerReview>,
}

fn canonical_project_root(project_root: &Path) -> Result<PathBuf> {
    crate::project_trust::project_root(project_root)
}

fn fingerprint(config: &McpConfig) -> Result<String> {
    Ok(
        crate::project_trust::digest_json(&serde_json::to_value(&config.servers)?)
            .trim_start_matches("sha256:")
            .to_owned(),
    )
}

/// The exact executable project snapshot, before per-user approval can disable it.
pub(super) fn project_config(project_root: &Path) -> McpConfig {
    let mut config = McpConfig::load_project_locals(project_root);
    let plugins = super::plugin_source::load_for_dir(Some(project_root));
    for (name, server) in plugins.servers {
        if plugins
            .sources
            .get(&name)
            .is_some_and(|source| super::is_project_mcp_source(source))
        {
            config.servers.entry(name).or_insert(server);
        }
    }
    config.expand_environment_variables();
    config
}

pub(super) fn server_fingerprint(project_root: &Path, name: &str) -> Option<String> {
    let config = project_config(project_root);
    let server = config.servers.get(name)?;
    match serde_json::to_value(server) {
        Ok(value) => Some(crate::project_trust::digest_json(&value)),
        Err(error) => {
            crate::logging::warn(&format!("Cannot fingerprint project MCP server: {error}"));
            None
        }
    }
}

pub(super) fn review_project_config(
    project_root: &Path,
    config: &McpConfig,
) -> Result<Option<ProjectMcpReview>> {
    if config.servers.is_empty() {
        return Ok(None);
    }
    let project_root = canonical_project_root(project_root)?;
    let servers = config
        .servers
        .iter()
        .map(|(name, config)| {
            (
                name.clone(),
                ProjectMcpServerReview {
                    name: name.clone(),
                    command: config.command.clone(),
                    args: config.args.clone(),
                    env: config
                        .env
                        .iter()
                        .map(|(key, value)| (key.clone(), value.clone()))
                        .collect(),
                },
            )
        })
        .collect::<BTreeMap<_, _>>()
        .into_values()
        .collect();
    Ok(Some(ProjectMcpReview {
        project_root,
        fingerprint: fingerprint(config)?,
        servers,
    }))
}

pub fn project_mcp_review(project_root: &Path) -> Result<Option<ProjectMcpReview>> {
    let mut config = project_config(project_root);
    config.servers.retain(|_, server| server.is_stdio());
    review_project_config(project_root, &config)
}

/// Digest stored in the shared project trust store for `review`.
fn store_digest(review: &ProjectMcpReview) -> String {
    format!("sha256:{}", review.fingerprint)
}

pub(super) fn project_snapshot_trusted(project_root: &Path) -> bool {
    match project_mcp_review(project_root) {
        Ok(Some(review)) => project_mcp_is_trusted(&review),
        Ok(None) => false,
        Err(error) => {
            crate::logging::warn(&format!(
                "Project MCP review failed; commands remain untrusted: {error}"
            ));
            false
        }
    }
}

pub fn project_mcp_is_trusted(review: &ProjectMcpReview) -> bool {
    crate::project_trust::is_trusted(
        &review.project_root,
        crate::project_trust::Scope::Mcp,
        &store_digest(review),
    )
}

pub fn trust_project_mcp(review: &ProjectMcpReview) -> Result<()> {
    crate::project_trust::grant(
        &review.project_root,
        crate::project_trust::Scope::Mcp,
        &store_digest(review),
    )
    .map(drop)
}

#[cfg(test)]
use super::revoke_project_mcp;

fn key_looks_secret(key: &str) -> bool {
    let key = key.to_ascii_uppercase();
    [
        "KEY",
        "TOKEN",
        "SECRET",
        "PASSWORD",
        "PASSWD",
        "CREDENTIAL",
        "AUTH",
    ]
    .iter()
    .any(|word| key.contains(word))
}

/// What the `mcp` scope would let `path`'s project run, for `jcode trust`.
pub fn mcp_scope_review(path: &Path) -> Result<Option<crate::project_trust::ScopeReview>> {
    let Some(review) = project_mcp_review(path)? else {
        return Ok(None);
    };
    let mut redacted = false;
    let mut lines = Vec::new();
    for server in &review.servers {
        use crate::project_trust::safe_terminal_text as safe;
        lines.push(format!("  - {}", safe(&server.name)));
        lines.push(format!("    command: {:?}", safe(&server.command)));
        if !server.args.is_empty() {
            lines.push("    arguments:".to_string());
            lines.extend(
                server
                    .args
                    .iter()
                    .map(|arg| format!("      - {:?}", safe(arg))),
            );
        }
        if !server.env.is_empty() {
            lines.push("    environment:".to_string());
            for (key, value) in &server.env {
                let assignment = format!("{key}={value}");
                let mut shown = crate::message::redact_secrets(&assignment);
                // Opaque values under bare names (`TOKEN`, `PASSWORD`, ...)
                // have no recognisable shape, so also judge by the key.
                if shown == assignment && key_looks_secret(key) {
                    shown = format!("{key}=[redacted]");
                }
                redacted |= shown != assignment;
                lines.push(format!("      - {:?}", safe(&shown)));
            }
        }
    }
    Ok(Some(crate::project_trust::ScopeReview {
        scope: crate::project_trust::Scope::Mcp,
        digest: store_digest(&review),
        lines,
        item_count: review.servers.len(),
        redacted,
    }))
}

#[cfg(test)]
include!("trust_tests.rs");

#[cfg(test)]
#[path = "trust_compat_tests.rs"]
mod compatibility_tests;

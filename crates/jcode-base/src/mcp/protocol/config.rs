// Purpose: Represent source and consent metadata, merge server definitions and expand environment expressions.
// Invariants: Keep runtime provenance out of saved files, prefer existing stdio over remote twins and preserve unresolved references.
// Outbound module/file tree:
// crates/jcode-base/src/mcp/protocol/config.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/mcp/protocol.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [runtime]
// ├── external: jcode_env [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/mcp/protocol/config.rs
// ├── crates/jcode-app-core/src/server/comm_session_agent_def_tests.rs
// ├── crates/jcode-app-core/src/server/comm_session_agent_hook_tests.rs
// ├── crates/jcode-app-core/src/server/comm_session_agent_policy_tests.rs
// ├── crates/jcode-app-core/src/server/comm_session_tests/model_updates.rs
// ├── crates/jcode-base/src/mcp/channel_project_tests.rs
// ├── crates/jcode-base/src/mcp/client/channel.rs
// ├── crates/jcode-base/src/mcp/manager.rs
// ├── crates/jcode-base/src/mcp/manager/connect.rs
// ├── crates/jcode-base/src/mcp/manager/guidance.rs
// ├── crates/jcode-base/src/mcp/manager/plugin_reload.rs
// ├── crates/jcode-base/src/mcp/manager/scope_tests.rs
// ├── crates/jcode-base/src/mcp/manager/tools.rs
// ├── crates/jcode-base/src/mcp/manager_channel_tests.rs
// ├── crates/jcode-base/src/mcp/manager_part_01_tests.rs
// ├── crates/jcode-base/src/mcp/plugin_config_tests.rs
// ├── crates/jcode-base/src/mcp/plugin_source.rs
// ├── crates/jcode-base/src/mcp/plugin_source_tests.rs
// ├── crates/jcode-base/src/mcp/pool.rs
// ├── crates/jcode-base/src/mcp/pool/sessions.rs
// ├── crates/jcode-base/src/mcp/pool/tests.rs
// ├── crates/jcode-base/src/mcp/project_approval.rs
// ├── crates/jcode-base/src/mcp/protocol.rs
// ├── crates/jcode-base/src/mcp/protocol/environment_tests.rs
// ├── crates/jcode-base/src/mcp/protocol/import_tests.rs
// ├── crates/jcode-base/src/mcp/protocol/load.rs
// ├── crates/jcode-base/src/mcp/protocol/precedence_tests.rs
// ├── crates/jcode-base/src/mcp/protocol/sources.rs
// ├── crates/jcode-base/src/mcp/protocol_tests.rs
// ├── crates/jcode-base/src/mcp/remote/reconnect_tests.rs
// ├── crates/jcode-base/src/mcp/trust.rs
// ├── crates/jcode-base/src/mcp/trust_compat_tests.rs
// ├── crates/jcode-base/src/mcp/trust_tests.rs
// └── crates/jcode-tui/src/tui/app/tui_lifecycle_startup.rs
use super::*;

pub(in crate::mcp) const PROJECT_SOURCE_PREFIX: &str = "plugin:project:";
pub(in crate::mcp) const USER_SOURCE_PREFIX: &str = "plugin:user:";
pub(in crate::mcp) const LOCAL_SOURCE_PREFIX: &str = "plugin:local:";

/// Full MCP configuration file
#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct McpConfig {
    /// Server map. Accepts the canonical Claude Code key `mcpServers` as well as
    /// jcode's historical `servers` key.
    #[serde(default, alias = "mcpServers")]
    pub servers: std::collections::HashMap<String, McpServerConfig>,
    /// Config file each server was read from (`~/.jcode/mcp.json`,
    /// `.mcp.json`, ...), for `/mcp`. Filled by [`McpConfig::load_for_dir`].
    #[serde(skip)]
    pub sources: std::collections::HashMap<String, String>,
    /// Project-file servers waiting for the "New MCP server found in this
    /// project" approval; they stay disabled until approved.
    #[serde(skip)]
    pub pending_approval: std::collections::BTreeSet<String>,
}

/// Project config files a cloned repository can ship. Their servers need
/// approval before they start, as in Claude Code.
pub const PROJECT_MCP_FILES: [&str; 3] = [".jcode/mcp.json", ".mcp.json", ".claude/mcp.json"];

/// Project plugins carry full provenance but require the same approval as
/// repository MCP files, including when connected manually after discovery.
pub fn is_project_mcp_source(source: &str) -> bool {
    PROJECT_MCP_FILES.contains(&source)
        || source.starts_with(PROJECT_SOURCE_PREFIX)
        || source.starts_with(LOCAL_SOURCE_PREFIX)
}

/// Whether a tracked source comes from an enabled plugin contribution.
pub fn is_plugin_mcp_source(source: &str) -> bool {
    source.starts_with(USER_SOURCE_PREFIX)
        || source.starts_with(PROJECT_SOURCE_PREFIX)
        || source.starts_with(LOCAL_SOURCE_PREFIX)
}

/// Source label for `projects.<this dir>.mcpServers` in `~/.claude.json`,
/// Claude Code's "local" scope (private to you in this project).
pub const LOCAL_CLAUDE_SOURCE: &str = "~/.claude.json [project]";

/// One project's answers to the approval prompt.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct ProjectMcpApprovals {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub approved: Vec<String>,
    /// Exact configurations approved by the per-server prompt. Legacy name-only entries need review again.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub fingerprints: std::collections::BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rejected: Vec<String>,
    /// "Use this and all future MCP servers in this project".
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub all: bool,
}

/// Where a project-file server stands with the user's approval.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectServerState {
    Approved,
    Pending,
    Rejected,
}

/// The three answers Claude Code offers for a new project server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpApproval {
    Approve,
    ApproveAll,
    Reject,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct UnresolvedEnvironmentVariable {
    pub(super) server: String,
    pub(super) variable: String,
}

fn valid_environment_variable_name(name: &str) -> bool {
    let mut chars = name.chars();
    matches!(chars.next(), Some('_' | 'A'..='Z' | 'a'..='z'))
        && chars.all(|ch| matches!(ch, '_' | 'A'..='Z' | 'a'..='z' | '0'..='9'))
}

/// Expand Claude Code's documented `${VAR}` and `${VAR:-default}` syntax in a
/// single config string. Unsupported/malformed expressions are preserved.
pub(super) fn expand_environment_string<F>(
    value: &str,
    lookup: &F,
    unresolved: &mut std::collections::BTreeSet<String>,
) -> String
where
    F: Fn(&str) -> Option<String>,
{
    let mut output = String::with_capacity(value.len());
    let mut remainder = value;

    while let Some(start) = remainder.find("${") {
        output.push_str(&remainder[..start]);
        let expression_start = start + 2;
        let Some(relative_end) = remainder[expression_start..].find('}') else {
            output.push_str(&remainder[start..]);
            return output;
        };
        let end = expression_start + relative_end;
        let expression = &remainder[expression_start..end];
        let (variable, default) = match expression.split_once(":-") {
            Some((variable, default)) => (variable, Some(default)),
            None => (expression, None),
        };
        let literal = &remainder[start..=end];

        if !valid_environment_variable_name(variable) {
            output.push_str(literal);
        } else if let Some(expanded) = lookup(variable) {
            output.push_str(&expanded);
        } else if let Some(default) = default {
            output.push_str(default);
        } else {
            unresolved.insert(variable.to_string());
            output.push_str(literal);
        }

        remainder = &remainder[end + 1..];
    }

    output.push_str(remainder);
    output
}

impl McpConfig {
    /// Load config from file
    pub fn load_from_file(path: &std::path::Path) -> anyhow::Result<Self> {
        let content = std::fs::read_to_string(path)?;
        Ok(serde_json::from_str(&content)?)
    }

    /// Save config to a JSON file
    pub fn save_to_file(&self, path: &std::path::Path) -> anyhow::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(self)?;
        std::fs::write(path, json)?;
        Ok(())
    }

    /// Expand environment references only after all config sources have been
    /// merged. This avoids warning about shadowed definitions and ensures every
    /// downstream consumer, including the tool-schema cache, sees the exact
    /// values that will be passed to the MCP process.
    pub(super) fn expand_environment_variables_with<F>(
        &mut self,
        lookup: F,
    ) -> Vec<UnresolvedEnvironmentVariable>
    where
        F: Fn(&str) -> Option<String>,
    {
        let mut warnings = Vec::new();

        for (server_name, config) in &mut self.servers {
            let plugin_root = self
                .sources
                .get(server_name)
                .filter(|source| is_plugin_mcp_source(source))
                .and_then(|_| config.env.get("CLAUDE_PLUGIN_ROOT").cloned());
            let plugin_data = self
                .sources
                .get(server_name)
                .filter(|source| is_plugin_mcp_source(source))
                .and_then(|_| config.env.get("CLAUDE_PLUGIN_DATA").cloned());
            let lookup = |variable: &str| {
                if variable == "CLAUDE_PLUGIN_DATA" && plugin_data.is_some() {
                    plugin_data.clone()
                } else if variable == "CLAUDE_PLUGIN_ROOT" && plugin_root.is_some() {
                    plugin_root.clone()
                } else {
                    lookup(variable)
                }
            };
            let mut unresolved = std::collections::BTreeSet::new();
            config.command = expand_environment_string(&config.command, &lookup, &mut unresolved);
            for arg in &mut config.args {
                *arg = expand_environment_string(arg, &lookup, &mut unresolved);
            }
            for (key, value) in &mut config.env {
                // Intrinsic filesystem paths may themselves contain `${...}`.
                // Do not recursively interpret them as environment syntax.
                if !((key == "CLAUDE_PLUGIN_ROOT" && plugin_root.is_some())
                    || (key == "CLAUDE_PLUGIN_DATA" && plugin_data.is_some()))
                {
                    *value = expand_environment_string(value, &lookup, &mut unresolved);
                }
            }
            if let Some(url) = &mut config.url {
                *url = expand_environment_string(url, &lookup, &mut unresolved);
            }
            for value in config.headers.values_mut() {
                *value = expand_environment_string(value, &lookup, &mut unresolved);
            }

            warnings.extend(
                unresolved
                    .into_iter()
                    .map(|variable| UnresolvedEnvironmentVariable {
                        server: server_name.clone(),
                        variable,
                    }),
            );
        }

        warnings.sort();
        warnings
    }

    pub(in crate::mcp) fn expand_environment_variables(&mut self) {
        let warnings =
            self.expand_environment_variables_with(|variable| jcode_env::var(variable).ok());
        for warning in warnings {
            crate::logging::warn(&format!(
                "MCP: Server '{}' references unset environment variable '{}'; leaving '${{{}}}' unexpanded",
                warning.server, warning.variable, warning.variable
            ));
        }
    }

    /// [`Self::merge_servers_preferring_runnable`], recording where every
    /// server that `incoming` actually supplies came from: its own recorded
    /// source when it has one, else `source`.
    pub(super) fn merge_tracked(&mut self, incoming: Self, source: &str) {
        for (name, cfg) in &incoming.servers {
            let kept_existing = self
                .servers
                .get(name)
                .is_some_and(|current| current.is_stdio() && !cfg.is_stdio());
            if !kept_existing {
                let source = incoming.sources.get(name).map_or(source, String::as_str);
                self.sources.insert(name.clone(), source.to_string());
            }
        }
        Self::merge_servers_preferring_runnable(&mut self.servers, incoming.servers);
    }

    fn enabled_overrides_path() -> Option<std::path::PathBuf> {
        crate::storage::jcode_dir()
            .ok()
            .map(|dir| dir.join("mcp-enabled.json"))
    }

    /// Servers enabled or disabled from `/mcp`, kept in
    /// `~/.jcode/mcp-enabled.json` (`{"server": false}`) so toggling never
    /// rewrites a source file such as Claude Code's `~/.claude.json`.
    pub fn enabled_overrides() -> std::collections::HashMap<String, bool> {
        Self::enabled_overrides_path()
            .filter(|path| path.exists())
            .and_then(|path| crate::storage::read_json(&path).ok())
            .unwrap_or_default()
    }

    pub fn set_enabled_override(name: &str, enabled: bool) -> anyhow::Result<()> {
        let path = Self::enabled_overrides_path()
            .ok_or_else(|| anyhow::anyhow!("jcode home directory is unavailable"))?;
        let mut overrides = Self::enabled_overrides();
        overrides.insert(name.to_string(), enabled);
        crate::storage::write_json(&path, &overrides)
    }

    /// Merge `incoming` over `existing`, except that a remote (HTTP/SSE) entry
    /// never displaces a local stdio entry for the same name.
    ///
    /// Issue #653: a `type: http` entry in `~/.claude.json` used to overwrite a
    /// working stdio server from `~/.jcode/mcp.json`. Remote servers are now
    /// runnable, but a remote twin of a working local server typically needs a
    /// separate login, so the local server keeps winning to avoid surprising
    /// existing setups.
    pub(super) fn merge_servers_preferring_runnable(
        existing: &mut std::collections::HashMap<String, McpServerConfig>,
        incoming: std::collections::HashMap<String, McpServerConfig>,
    ) {
        for (name, cfg) in incoming {
            if let Some(current) = existing.get(&name)
                && current.is_stdio()
                && !cfg.is_stdio()
            {
                crate::logging::info(&format!(
                    "MCP: Keeping existing stdio server '{}'; ignoring {} definition from a lower-precedence config",
                    name,
                    cfg.transport.as_deref().unwrap_or("http")
                ));
                continue;
            }
            existing.insert(name, cfg);
        }
    }
}

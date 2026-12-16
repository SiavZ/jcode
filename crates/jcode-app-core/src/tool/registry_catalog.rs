//! Purpose: Publish sorted tool definitions and resolve session policy against current and historical MCP aliases.
//! Invariants: Registration changes update the current identity map under the catalog writer. Retired aliases remain available for policy checks.
//! Outbound module/file tree:
//! crates/jcode-app-core/src/tool/registry_catalog.rs
//! ├── crates/jcode-app-core/src/tool/mod.rs
//! ├── crates/jcode-app-core/src/tool/name_policy.rs
//! ├── crates/jcode-app-core/src/tool/policy/session.rs
//! ├── crates/jcode-app-core/src/tool/sdk.rs
//! ├── crates/jcode-base/src/mcp/tool.rs
//! ├── external: anyhow [runtime]
//! ├── external: jcode_message_types [runtime]
//! ├── external: jcode_tool_types [runtime]
//! └── external: std [runtime]

use super::*;

/// The unified schema may be exposed for a restricted MCP allowlist. That
/// must not grant management privileges or bypass a disabled legacy surface.
pub(super) fn ensure_mcp_action_allowed(session_id: &str, surface: &str) -> Result<()> {
    session_tool_policy(session_id).map_or(Ok(()), |policy| policy.admit_mcp_surface(surface))
}

pub(crate) fn tool_name_is_disabled(disabled: &HashSet<String>, name: &str) -> bool {
    disabled.contains(name) || (disabled.contains("mcp") && is_mcp_tool_name(name))
}

pub(super) fn is_fixed_mcp_tool(name: &str) -> bool {
    matches!(name, "mcp_search" | "mcp_call")
}

pub(super) fn is_mcp_tool_name(name: &str) -> bool {
    name == "mcp" || name.starts_with("mcp__") || is_fixed_mcp_tool(name)
}

/// Apply the current session policy to an MCP server tool invoked through a
/// fixed deferred surface. Explicitly enabling the fixed surface authorizes its
/// underlying MCP calls, while per-tool allow/deny entries remain effective.
#[cfg(test)]
pub(crate) fn session_mcp_dispatch_is_allowed(
    session_id: &str,
    dispatched_name: &str,
    fixed_surface: &str,
) -> bool {
    session_mcp_alias_is_allowed(session_id, dispatched_name, dispatched_name, fixed_surface)
}

/// Enforce both the actual alias and the legacy normalized identity. A deny on
/// either spelling wins, including when the caller uses the deferred surface.
pub(crate) fn session_mcp_alias_is_allowed(
    session_id: &str,
    alias: &str,
    legacy_name: &str,
    fixed_surface: &str,
) -> bool {
    session_tool_policy(session_id).is_none_or(|policy| {
        policy.admits_mcp_identities([alias, legacy_name].into_iter(), fixed_surface)
    })
}

/// Aliases are surface-dependent, but policy follows original identities for
/// the lifetime of the registry, including aliases retired after a reconnect.
#[derive(Default)]
pub(super) struct McpPolicyIndex {
    current: HashMap<String, (String, String)>,
    history: HashMap<(String, String), HashSet<String>>,
}

impl Registry {
    /// Get all tool definitions for the API
    pub async fn definitions(
        &self,
        allowed_tools: Option<&HashSet<String>>,
    ) -> Vec<ToolDefinition> {
        let tools = self.tools.read().await;
        let mut defs: Vec<ToolDefinition> = tools
            .iter()
            .filter(|(_, tool)| tool.model_visible())
            .filter(|(name, _)| allowed_tools.is_none_or(|set| self.tool_is_allowed(set, name)))
            .map(|(name, tool)| {
                let mut def = tool.to_definition();
                // Use registry key as the tool name (important for MCP tools where
                // the registry key is "mcp__server__tool" but Tool::name() returns
                // just the raw tool name)
                if def.name != *name {
                    def.name = name.clone();
                }
                def
            })
            .collect();

        // Sort by name for deterministic ordering - critical for prompt cache hits
        defs.sort_by(|a, b| a.name.cmp(&b.name));
        defs
    }

    pub async fn tool_names(&self) -> Vec<String> {
        let tools = self.tools.read().await;
        tools.keys().cloned().collect()
    }

    /// Tool definitions a session may call, honoring its registered allow and
    /// deny policy. Per-server MCP tools are always listed individually and
    /// legacy `mcp_search`/`mcp_call` aliases stay hidden. Scripts may use
    /// unified `mcp` discovery/calls or address server tools directly.
    /// Used by `codemode`.
    pub(crate) async fn definitions_for_session(&self, session_id: &str) -> Vec<ToolDefinition> {
        let policy = session_tool_policy(session_id);
        let allowed = policy.as_ref().and_then(|p| p.allowed_tools.clone());
        let mut defs = self.definitions(allowed.as_ref()).await;
        if let Some(policy) = policy.as_ref() {
            defs.retain(|def| {
                !self.tool_is_disabled(&policy.disabled_tools, &def.name)
                    && policy
                        .additional_allowlists
                        .iter()
                        .all(|list| self.tool_is_allowed(list, &def.name))
            });
        }
        defs.retain(|def| !is_fixed_mcp_tool(&def.name));
        defs.retain(|def| creation_allows(session_id, &def.name));
        defs
    }

    /// Resolve tool name aliases.
    ///
    /// When using OAuth, the API presents tools with Claude Code names
    /// (e.g. `file_grep`, `shell_exec`). The model uses those names in
    /// sub-tool calls (e.g. inside `batch`), but our registry uses internal
    /// names (`grep`, `bash`). This mapping ensures both forms resolve
    /// correctly.
    ///
    /// The canonical mapping lives in `jcode-tool-types::resolve_tool_name` so
    /// lower-level crates (e.g. config) can normalize tool names without
    /// depending on the tool subsystem; this method delegates to it.
    pub(crate) fn resolve_tool_name(name: &str) -> &str {
        jcode_tool_types::resolve_tool_name(name)
    }

    /// Resolve a model-supplied tool name for a session: strips a
    /// `functions.` namespace and maps aliases, but leaves SDK custom tool
    /// names untouched so they are never rewritten to a built-in.
    pub(crate) fn resolve_tool_name_for_session<'a>(session_id: &str, name: &'a str) -> &'a str {
        let unqualified_name = name.strip_prefix("functions.").unwrap_or(name);
        if sdk::custom(session_id, unqualified_name) {
            unqualified_name
        } else {
            Self::resolve_tool_name(unqualified_name)
        }
    }

    /// Register a tool dynamically (for MCP tools, etc.)
    pub async fn register(&self, name: String, tool: Arc<dyn Tool>) {
        let mut tools = self.tools.write().await;
        let is_mcp = tool.mcp_identity().is_some();
        tools.insert(name, tool);
        if is_mcp {
            self.record_mcp_surface(&tools);
        }
    }

    /// Unregister a tool
    pub async fn unregister(&self, name: &str) -> Option<Arc<dyn Tool>> {
        let mut tools = self.tools.write().await;
        let removed = tools.remove(name);
        self.record_mcp_surface(&tools);
        removed
    }

    /// Unregister all tools matching a prefix
    pub async fn unregister_prefix(&self, prefix: &str) -> Vec<String> {
        let mut tools = self.tools.write().await;
        let to_remove: Vec<String> = tools
            .keys()
            .filter(|k| k.starts_with(prefix))
            .cloned()
            .collect();
        for name in &to_remove {
            tools.remove(name);
        }
        self.record_mcp_surface(&tools);
        to_remove
    }

    pub(super) fn record_mcp_surface(&self, tools: &HashMap<String, Arc<dyn Tool>>) {
        let mut index = self.mcp_policy.write().unwrap_or_else(|e| e.into_inner());
        index.current.clear();
        for (alias, tool) in tools {
            if let Some((server, raw)) = tool.mcp_identity() {
                let identity = (server.to_string(), raw.to_string());
                index.current.insert(alias.clone(), identity.clone());
                let names = index.history.entry(identity).or_default();
                names.insert(alias.clone());
                names.insert(crate::mcp::dispatch_name(server, raw));
            }
        }
    }

    /// Original `(server, tool)` for a registered MCP alias.
    pub(crate) fn mcp_identity_for_alias(&self, alias: &str) -> Option<(String, String)> {
        self.mcp_policy
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .current
            .get(alias)
            .cloned()
    }

    pub(super) fn mcp_alias(&self, server: &str, raw: &str) -> Option<String> {
        self.mcp_policy
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .current
            .iter()
            .find(|(_, identity)| identity.0 == server && identity.1 == raw)
            .map(|(alias, _)| alias.clone())
    }

    fn mcp_policy_names(&self, server: &str, raw: &str) -> HashSet<String> {
        let index = self.mcp_policy.read().unwrap_or_else(|e| e.into_inner());
        let mut names = index
            .history
            .get(&(server.into(), raw.into()))
            .map_or_else(HashSet::new, Clone::clone);
        names.insert(crate::mcp::dispatch_name(server, raw));
        names
    }

    fn policy_names(&self, name: &str) -> HashSet<String> {
        let index = self.mcp_policy.read().unwrap_or_else(|e| e.into_inner());
        let mut names = index
            .current
            .get(name)
            .and_then(|identity| index.history.get(identity))
            .map_or_else(HashSet::new, Clone::clone);
        names.insert(name.to_string());
        names
    }

    pub(crate) fn tool_is_allowed(&self, allowed: &HashSet<String>, name: &str) -> bool {
        self.policy_names(name)
            .iter()
            .any(|name| tool_name_is_allowed(allowed, name))
    }

    pub(crate) fn tool_is_disabled(&self, disabled: &HashSet<String>, name: &str) -> bool {
        self.policy_names(name)
            .iter()
            .any(|name| tool_name_is_disabled(disabled, name))
    }

    /// Whether this exact configured server has registered tools. Dispatch
    /// aliases are normalized and may be collision-suffixed, so callers must
    /// not infer server membership by matching a name prefix.
    pub fn has_mcp_tools_for_server(&self, server: &str) -> bool {
        self.mcp_policy
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .current
            .values()
            .any(|(owner, _)| owner == server)
    }

    pub(super) fn mcp_dispatch_is_allowed(
        &self,
        session: &str,
        server: &str,
        raw: &str,
        alias: &str,
        surface: &str,
    ) -> bool {
        let mut names = self.mcp_policy_names(server, raw);
        names.insert(alias.to_string());
        session_tool_policy(session).is_none_or(|policy| {
            policy.admits_mcp_identities(names.iter().map(String::as_str), surface)
        })
    }
}

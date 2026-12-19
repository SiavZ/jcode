// Purpose: List visible tool and MCP names, execute tools directly, record manual tool use and results, and validate a tool against session policy.
// Invariants: A tool outside the creation ceiling, allowlist or enabled set is rejected before execution.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/turn_execution/tool_access.rs
// ├── crates/jcode-app-core/src/agent/turn_execution.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/tool/sdk.rs
// ├── crates/jcode-base/src/config.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
use super::*;

impl Agent {
    pub async fn tool_names(&self) -> Vec<String> {
        self.tool_definitions_for_debug()
            .await
            .into_iter()
            .map(|tool| tool.name)
            .collect()
    }

    /// Per-server MCP tool names the session can see, for the client header's
    /// `mcp:` inventory.
    ///
    /// Equivalent to filtering [`Self::tool_names`] for `mcp__*`, but reads only
    /// registry keys: building full definitions (every schema, sorted, SDK
    /// overlay applied) just to count names took up to ~40ms on the bootstrap
    /// History path that gates the client's first settled frame.
    pub async fn visible_mcp_tool_names(&self) -> Vec<String> {
        // Mirrors `apply_mcp_tool_exposure`: on the unified `mcp` surface
        // per-server definitions are not exposed.
        if !self.native_deferred_mcp()
            && !matches!(self.mcp_tools_mode, crate::config::McpToolsMode::Eager)
        {
            return Vec::new();
        }
        let sdk = crate::tool::sdk::config(&self.session.id);
        let enabled: Option<HashSet<String>> = sdk
            .as_ref()
            .and_then(|c| c.enabled.as_ref())
            .map(|names| names.iter().cloned().collect());
        let allowed = enabled.as_ref().or(self.allowed_tools.as_ref());
        let sdk_disabled: HashSet<String> = sdk
            .as_ref()
            .into_iter()
            .flat_map(|c| c.disabled.iter().cloned())
            .collect();
        let mut names: Vec<String> = self
            .registry
            .tool_names()
            .await
            .into_iter()
            .filter(|name| name.starts_with("mcp__"))
            .filter(|name| crate::tool::creation_allows(&self.session.id, name))
            .filter(|name| allowed.is_none_or(|set| self.registry.tool_is_allowed(set, name)))
            .filter(|name| {
                enabled.is_some()
                    || self.disabled_tools.is_empty()
                    || !self.registry.tool_is_disabled(&self.disabled_tools, name)
            })
            .filter(|name| {
                sdk_disabled.is_empty() || !self.registry.tool_is_disabled(&sdk_disabled, name)
            })
            .collect();
        names.sort();
        names
    }

    pub async fn execute_tool(
        &self,
        name: &str,
        input: serde_json::Value,
    ) -> Result<crate::tool::ToolOutput> {
        self.validate_tool_allowed(name)?;

        let call_id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| format!("debug-{}", d.as_millis()))
            .unwrap_or_else(|_| "debug".to_string());
        let ctx = ToolContext {
            session_id: self.session.id.clone(),
            message_id: self.session.id.clone(),
            tool_call_id: call_id,
            working_dir: self.working_dir().map(PathBuf::from),
            stdin_request_tx: self.stdin_request_tx.clone(),
            graceful_shutdown_signal: Some(self.graceful_shutdown.clone()),
            execution_mode: ToolExecutionMode::Direct,
        };
        self.registry.execute(name, input, ctx).await
    }

    pub fn add_manual_tool_use(
        &mut self,
        tool_call_id: String,
        tool_name: String,
        input: serde_json::Value,
    ) -> Result<String> {
        let message_id = self.add_message(
            Role::Assistant,
            vec![ContentBlock::ToolUse {
                id: tool_call_id,
                name: tool_name,
                input,
                thought_signature: None,
            }],
        );
        self.session.save()?;
        Ok(message_id)
    }

    pub fn add_manual_tool_result(
        &mut self,
        tool_call_id: String,
        output: crate::tool::ToolOutput,
        duration_ms: u64,
    ) -> Result<()> {
        let blocks = tool_output_to_content_blocks(tool_call_id, output);
        self.add_message_with_duration(Role::User, blocks, Some(duration_ms));
        self.session.save()?;
        Ok(())
    }

    pub fn add_manual_tool_error(
        &mut self,
        tool_call_id: String,
        error: String,
        duration_ms: u64,
    ) -> Result<()> {
        self.add_message_with_duration(
            Role::User,
            vec![ContentBlock::ToolResult {
                tool_use_id: tool_call_id,
                content: error,
                is_error: Some(true),
            }],
            Some(duration_ms),
        );
        self.session.save()?;
        Ok(())
    }

    pub(in crate::agent) fn validate_tool_allowed(&self, name: &str) -> Result<()> {
        let unqualified_name = name.strip_prefix("functions.").unwrap_or(name);
        let name = if crate::tool::sdk::custom(&self.session.id, unqualified_name) {
            unqualified_name
        } else {
            Registry::resolve_tool_name(unqualified_name)
        };
        anyhow::ensure!(
            crate::tool::creation_allows(&self.session.id, name),
            "Tool '{}' is not allowed by session creation policy",
            name
        );
        let mut sdk_enabled = false;
        if let Some(config) = crate::tool::sdk::config(&self.session.id) {
            let disabled = config.disabled.into_iter().collect();
            anyhow::ensure!(
                !self.registry.tool_is_disabled(&disabled, name),
                "Tool '{}' is disabled",
                name
            );
            if config.custom.iter().any(|t| t.name == name) {
                return Ok(());
            }
            if let Some(enabled) = config.enabled {
                let allowed = enabled.into_iter().collect();
                anyhow::ensure!(
                    self.registry.tool_is_allowed(&allowed, name),
                    "Tool '{}' is not allowed",
                    name
                );
                sdk_enabled = true;
            }
        }
        let is_desktop = self.is_desktop_selfdev();
        if is_desktop && matches!(name, "selfdev" | "debug_socket") {
            return Err(anyhow::anyhow!(
                "Tool '{}' targets Jcode CLI, not Desktop. Use 'desktop_selfdev' in Desktop self-development mode.",
                name
            ));
        }
        if !is_desktop && name == "desktop_selfdev" {
            return Err(anyhow::anyhow!(
                "Tool 'desktop_selfdev' is only available in a Jcode Desktop source checkout."
            ));
        }
        if (self.session.is_canary || is_desktop) && name == "jcode_docs" {
            return Err(anyhow::anyhow!(
                "Tool 'jcode_docs' is disabled in self-development mode. Read the working tree documentation instead."
            ));
        }
        if sdk_enabled {
            return Ok(());
        }
        if let Some(allowed) = self.allowed_tools.as_ref()
            && !self.registry.tool_is_allowed(allowed, name)
        {
            return Err(anyhow::anyhow!("Tool '{}' is not allowed", name));
        }
        if self.registry.tool_is_disabled(&self.disabled_tools, name) {
            return Err(anyhow::anyhow!("Tool '{}' is disabled", name));
        }
        Ok(())
    }
}

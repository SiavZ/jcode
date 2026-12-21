// Purpose: Build, filter and lock the per-session tool definition list, applying SDK overlays, deferral, MCP exposure modes and provider-native deferred MCP.
// Invariants: The locked snapshot only rebuilds once when late MCP tools appear in eager mode, keeping the provider prompt cache stable otherwise.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/turn_execution/tool_definitions.rs
// ├── crates/jcode-app-core/src/agent/turn_execution.rs
// ├── crates/jcode-app-core/src/tool/clock.rs
// ├── crates/jcode-app-core/src/tool/communicate.rs
// ├── crates/jcode-app-core/src/tool/load_tools.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/tool/sdk.rs
// ├── crates/jcode-app-core/src/tool/selfdev/mod.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/instruction_sources.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/prompt.rs
// ├── crates/jcode-provider-core/src/lib.rs
// └── crates/jcode-provider-core/src/reasoning.rs
use super::*;

impl Agent {
    pub(in crate::agent) fn add_inline_html(&self, tools: &mut Vec<ToolDefinition>) {
        use crate::tool::{Tool, inline_html};
        if inline_html::enabled(&self.session.id)
            && self.validate_tool_allowed(inline_html::NAME).is_ok()
            && !tools.iter().any(|tool| tool.name == inline_html::NAME)
        {
            tools.push(inline_html::InlineHtml.to_definition());
        }
    }

    pub(in crate::agent) async fn tool_definitions(&mut self) -> Vec<ToolDefinition> {
        use crate::tool::Tool;
        let mut tools = self.cached_tool_definitions().await;
        // Apply after the locked snapshot so another client resuming this
        // session neither inherits nor misses the issuing client's renderer.
        self.add_inline_html(&mut tools);
        // Offer the client clock for Persistent, including API sessions that
        // can no longer add hosted tools after compaction. The provider drops
        // the function whenever it can use a native clock instead.
        if self.provider.reasoning_effort().as_deref() == Some("persistent")
            && jcode_provider_core::reasoning::supports_openai_persistent(&self.provider.model())
            && self.validate_tool_allowed("clock").is_ok()
            && !tools.iter().any(|tool| tool.name == "clock")
        {
            tools.push(crate::tool::clock::Clock.to_definition());
        }
        tools
    }

    async fn cached_tool_definitions(&mut self) -> Vec<ToolDefinition> {
        if self.session.is_canary {
            self.registry.register_selfdev_tools().await;
        }

        // Provider-native deferred MCP loading: MCP definitions live outside
        // the cached prefix, so the eager snapshot never changes when servers
        // connect, reconnect, or register late. Refresh the deferred subset
        // every turn instead of unlocking.
        let native = self.native_deferred_mcp();
        if self.locked_tools.is_some() && self.locked_tools_native_deferred != native {
            // The active provider's deferred-loading capability changed (model
            // or provider switch). The prefix changes with the provider anyway,
            // so rebuilding costs nothing extra and keeps MCP usable.
            logging::info(&format!(
                "Rebuilding tool snapshot: native deferred MCP loading {} after provider change",
                if native { "enabled" } else { "disabled" }
            ));
            self.locked_tools = None;
            self.mcp_late_register_resolved = false;
            self.cache_tracker.reset();
            self.kv_cache_monitor.reset();
        }
        if native {
            return self.native_deferred_tool_definitions().await;
        }

        // Return locked tools if available (prevents cache invalidation from
        // tools arriving asynchronously after the first API request).
        //
        // Exception: MCP servers connect on a background task and register
        // `mcp__*` tools seconds after the session starts — typically *after*
        // the first turn has already locked the snapshot. We deliberately do
        // NOT block the first turn on MCP connection: servers can be slow or
        // hang, and we want the user to be able to talk to the agent the moment
        // the session spawns. The price is that the first locked snapshot is
        // missing MCP tools, and the only other unlock path fires when the model
        // calls the `mcp` management tool — which it cannot do without first
        // seeing MCP tools (#206).
        //
        // So, exactly once per locked snapshot, if MCP tools have since appeared
        // in the registry, we rebuild. This is a single intentional provider
        // prompt-cache miss (the turn MCP tools first appear). The
        // `mcp_late_register_resolved` flag makes this a one-shot check so we do
        // not rescan the registry on every subsequent turn.
        // Every mode except explicit `eager` keeps a cache-stable MCP surface:
        // per-server tools registering later never change the locked list.
        let locked_uses_fixed_mcp_surface =
            self.mcp_tools_mode != crate::config::McpToolsMode::Eager;
        if locked_uses_fixed_mcp_surface && let Some(locked) = self.locked_tools.clone() {
            // Per-server tools may continue registering in the background, but
            // the fixed surface cannot change as a result. Avoid a provider
            // cache reset and registry scan; new tools are announced in the
            // transcript instead (see `announce_late_mcp_tools`).
            self.mcp_late_register_resolved = true;
            return locked;
        }
        if let Some(ref locked) = self.locked_tools {
            if self.mcp_late_register_resolved {
                return locked.clone();
            }
            if self.registry_has_new_mcp_tools(locked).await {
                logging::info(
                    "MCP tools registered after first turn locked the tool snapshot — \
                     rebuilding once to expose them. This is one intentional prompt-cache \
                     miss; we accept it so the agent is reachable immediately at spawn \
                     instead of blocking on MCP connection (#206).",
                );
                // Latch the one-shot guard and drop the stale snapshot directly.
                // We intentionally do NOT call `unlock_tools()` here, because that
                // re-arms the guard (it is the explicit-reload path) and would let
                // the recheck fire again on every later turn.
                self.mcp_late_register_resolved = true;
                self.locked_tools = None;
                self.cache_tracker.reset();
                self.kv_cache_monitor.reset();
            } else {
                // No MCP tools have appeared. They may still be connecting, so
                // leave the guard unset and re-check on the next turn. Once they
                // appear (or never do, after the registry settles) we stop.
                return locked.clone();
            }
        }

        let tools = self.build_filtered_tool_definitions().await;

        // Lock the tool list to prevent cache invalidation when more tools
        // arrive asynchronously mid-session.
        logging::info(&format!(
            "Locking tool list at {} tools for cache stability",
            tools.len()
        ));
        self.locked_tools = Some(tools.clone());
        self.locked_tools_native_deferred = false;
        // Per-server definitions in the snapshot itself (eager mode) are
        // already described to the model; never announce them again.
        self.announced_mcp_tools.extend(
            tools
                .iter()
                .filter(|tool| tool.name.starts_with("mcp__"))
                .map(|tool| tool.name.clone()),
        );
        tools
    }

    /// Whether this session exposes MCP tools through provider-native deferred
    /// loading (see [`ToolDefinition::defer_loading`]). Eager mode keeps
    /// top-level definitions. Auto and deferred prefer the native path when
    /// the active provider supports it, and falls back to the fixed
    /// `mcp` search/call surface otherwise.
    pub(crate) fn native_deferred_mcp(&self) -> bool {
        matches!(
            self.mcp_tools_mode,
            crate::config::McpToolsMode::Auto | crate::config::McpToolsMode::Deferred
        ) && self.provider.supports_deferred_tools()
    }

    /// Tool list for the native deferred MCP path.
    ///
    /// The eager part is locked exactly like the regular path. MCP
    /// definitions are appended as deferred on every turn from the live
    /// registry. They never enter the cached prefix, so adding, removing, or
    /// reconnecting servers costs no prompt-cache miss.
    async fn native_deferred_tool_definitions(&mut self) -> Vec<ToolDefinition> {
        let current = self.build_filtered_tool_definitions().await;
        let eager = match &self.locked_tools {
            // A snapshot locked before switching to the native path may still
            // carry eager MCP definitions; keep them eager for cache stability
            // (they are still callable) but never duplicate them as deferred.
            Some(locked) => locked.clone(),
            None => {
                let eager = ToolDefinition::eager(&current);
                logging::info(&format!(
                    "Locking eager tool list at {} tools for cache stability (MCP tools deferred)",
                    eager.len()
                ));
                self.locked_tools = Some(eager.clone());
                self.locked_tools_native_deferred = true;
                eager
            }
        };
        self.mcp_late_register_resolved = true;
        let mut tools = eager;
        let eager_names: HashSet<String> = tools.iter().map(|t| t.name.clone()).collect();
        tools.extend(
            current
                .into_iter()
                .filter(|t| t.defer_loading && !eager_names.contains(&t.name)),
        );
        tools
    }

    /// Build the agent's tool definitions from the registry, applying the
    /// session's `allowed_tools`, `disabled_tools`, and self-dev filters.
    pub(in crate::agent) async fn build_filtered_tool_definitions(&self) -> Vec<ToolDefinition> {
        self.build_filtered_tool_definitions_with(true).await
    }

    /// Filtered definitions before MCP exposure: includes per-server
    /// `mcp__*` definitions (with policy filters applied) even when the
    /// provider sees only the fixed search/call surface.
    pub(in crate::agent) async fn build_filtered_tool_definitions_raw(
        &self,
    ) -> Vec<ToolDefinition> {
        self.build_filtered_tool_definitions_with(false).await
    }

    async fn build_filtered_tool_definitions_with(
        &self,
        apply_mcp_exposure: bool,
    ) -> Vec<ToolDefinition> {
        let sdk = crate::tool::sdk::config(&self.session.id);
        let enabled = sdk
            .as_ref()
            .and_then(|c| c.enabled.as_ref())
            .map(|names| names.iter().cloned().collect());
        let allowed = enabled.as_ref().or(self.allowed_tools.as_ref());
        let mut tools = self.registry.definitions(allowed).await;
        if (self.hosted_jarvis.is_some()
            || sdk
                .as_ref()
                .is_some_and(|config| self.is_jarvis_root(config)))
            && let Some(swarm) = tools.iter_mut().find(|tool| tool.name == "swarm")
        {
            // Replace only the stock policy. Preserve a user's swarm-prompt.md
            // and let the SDK overlay below retain any custom tool definition.
            swarm.description = swarm.description.replace(
                crate::prompt::DEFAULT_SWARM_PROMPT.trim(),
                "Follow Jarvis root coordination. Delegate substantive execution, including single-lane work. Worker-owned todo lanes launch automatically, so do not spawn another worker for the same lane.",
            );
        }
        if enabled.is_none() && !self.disabled_tools.is_empty() {
            tools.retain(|tool| {
                !self
                    .registry
                    .tool_is_disabled(&self.disabled_tools, &tool.name)
            });
        }
        Self::apply_selfdev_tool_surface(
            &mut tools,
            self.session.is_canary,
            self.is_desktop_selfdev(),
        );
        if apply_mcp_exposure {
            self.apply_mcp_tool_exposure(&mut tools);
        }
        let mut tools = crate::tool::sdk::apply_definitions(&self.session.id, tools);
        if let Some(config) = sdk.as_ref() {
            let disabled = config.disabled.iter().cloned().collect();
            tools.retain(|tool| !self.registry.tool_is_disabled(&disabled, &tool.name));
        }
        if let Some(profile) = &self.session.agent_profile {
            let swarm_prompt = crate::instruction_sources::first_content(
                &profile.instruction_sources,
                crate::instruction_sources::InstructionSourceKind::SwarmPrompt,
            )
            .unwrap_or(crate::prompt::DEFAULT_SWARM_PROMPT)
            .trim();
            for tool in &mut tools {
                if tool.name == "swarm" {
                    tool.description =
                        crate::tool::communicate::CommunicateTool::description_with_prompt(
                            swarm_prompt,
                        );
                }
            }
        }
        // Rarely used built-ins ride the same native deferred path as MCP
        // tools, so the snapshot rebuild on a provider change covers them too.
        // An SDK tool that reuses a built-in name is the caller's own and stays.
        let loader = crate::tool::load_tools::LOAD_TOOLS_NAME;
        let sdk_disabled: HashSet<String> = sdk
            .iter()
            .flat_map(|config| config.disabled.iter().cloned())
            .collect();
        let loader_allowed = allowed.is_none_or(|set| self.registry.tool_is_allowed(set, loader))
            && !self.registry.tool_is_disabled(&self.disabled_tools, loader)
            && !self.registry.tool_is_disabled(&sdk_disabled, loader);
        crate::tool::load_tools::apply_deferral(
            &mut tools,
            self.native_deferred_mcp(),
            loader_allowed,
            |name| crate::tool::sdk::custom(&self.session.id, name),
        );
        tools.retain(|def| crate::tool::creation_allows(&self.session.id, &def.name));
        tools
    }

    /// Replace per-server MCP definitions with the fixed search/call surface
    /// according to the configured mode. Auto mode estimates the actual
    /// serialized, already-filtered definitions the provider would receive.
    fn apply_mcp_tool_exposure(&self, tools: &mut Vec<ToolDefinition>) {
        if self.native_deferred_mcp() {
            // Keep the unified MCP tool eager for discovery and management.
            // Search results load matching server definitions via references.
            for tool in tools.iter_mut() {
                if tool.name.starts_with("mcp__") {
                    tool.defer_loading = true;
                }
            }
            return;
        }
        // Only explicit `eager` puts per-server definitions in the cached
        // prefix. `auto` used to switch on a token threshold, but any MCP
        // change (late connect, `mcp connect`, crossing the threshold) then
        // rewrote the tool list and busted the whole prompt cache. On
        // providers without native deferred loading, `auto` therefore always
        // uses the fixed `mcp` search/call surface; the definitions
        // reach the model through the transcript instead.
        let deferred = !matches!(self.mcp_tools_mode, crate::config::McpToolsMode::Eager);

        if deferred {
            tools.retain(|tool| !tool.name.starts_with("mcp__"));
        }
    }

    /// Expose the `selfdev` tool only while running in self-development mode.
    /// Self-dev agents use the working tree rather than bundled `jcode_docs`,
    /// which can lag behind the source they are editing.
    ///
    /// The registry keeps the implementation available for self-dev sessions,
    /// but regular agents should not spend tool-list context on an internal
    /// development surface.
    fn apply_selfdev_tool_surface(
        tools: &mut Vec<ToolDefinition>,
        is_canary: bool,
        is_desktop: bool,
    ) {
        // Desktop development is a separate product mode, not a CLI canary.
        // Never advertise CLI build/reload or TUI debug sockets in that mode.
        if is_desktop {
            tools.retain(|tool| {
                !matches!(
                    tool.name.as_str(),
                    "selfdev" | "debug_socket" | "jcode_docs"
                )
            });
            return;
        }
        tools.retain(|tool| tool.name != "desktop_selfdev");
        if !is_canary {
            tools.retain(|tool| tool.name != "selfdev");
            return;
        }
        tools.retain(|tool| tool.name != "jcode_docs");
        for tool in tools.iter_mut() {
            if tool.name == "selfdev" {
                tool.description =
                    crate::tool::selfdev::SelfDevTool::description_for(true).to_string();
                tool.input_schema = crate::tool::selfdev::SelfDevTool::schema_for(true);
            }
        }
    }

    /// Returns true if the registry contains `mcp__*` tools (subject to the
    /// session's `allowed_tools` filter) that are not present in the currently
    /// locked snapshot. Used to detect the async MCP-registration race (#206).
    async fn registry_has_new_mcp_tools(&self, locked: &[ToolDefinition]) -> bool {
        let registry_names = self.registry.tool_names().await;
        let allowed = self.allowed_tools.as_ref();
        registry_names.iter().any(|name| {
            name.starts_with("mcp__")
                && allowed
                    .map(|set| self.registry.tool_is_allowed(set, name))
                    .unwrap_or(true)
                && !self.registry.tool_is_disabled(&self.disabled_tools, name)
                && !locked.iter().any(|t| &t.name == name)
        })
    }

    /// Get full tool definitions for debug introspection (bypasses lock)
    pub async fn tool_definitions_for_debug(&self) -> Vec<crate::message::ToolDefinition> {
        if self.session.is_canary {
            self.registry.register_selfdev_tools().await;
        }
        self.build_filtered_tool_definitions().await
    }
}

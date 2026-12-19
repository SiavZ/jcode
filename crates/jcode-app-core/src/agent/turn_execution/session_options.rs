// Purpose: Toggle per-session canary, debug, memory, custom system prompt, inline output tap, creation allowlist and client capability options.
// Invariants: Creation allowlists only narrow the existing ceiling, and the inline tail is published to the bus only while the tap is enabled.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/turn_execution/session_options.rs
// ├── crates/jcode-app-core/src/agent/turn_execution.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/tool/policy/mod.rs
// ├── crates/jcode-base/src/agent_profile.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/memory.rs
// ├── external: anyhow [runtime]
// └── external: tokio [runtime]
use super::*;

impl Agent {
    pub fn is_canary(&self) -> bool {
        self.session.is_canary
    }

    pub fn is_debug(&self) -> bool {
        self.session.is_debug
    }

    pub fn set_canary(&mut self, build_hash: &str) {
        if !self.session.is_canary {
            // Self-dev changes the tool surface, including hiding bundled docs.
            self.unlock_tools();
        }
        self.session.set_canary(build_hash);
        if let Err(err) = self.session.save() {
            logging::error(&format!("Failed to persist canary session state: {}", err));
        }
    }

    pub(crate) fn set_creation_tool_allowlist(&mut self, names: Vec<String>) -> Result<()> {
        anyhow::ensure!(
            !(self.provider.owns_agent_loop() || self.provider.handles_tools_internally()),
            "Restricted sessions require a provider that executes tools through Jcode"
        );
        let mut allowed = self
            .session
            .tool_allowlist
            .as_ref()
            .map(|names| names.iter().cloned().collect());
        crate::tool::policy::apply_tool_restriction(
            &mut allowed,
            &mut Default::default(),
            Some(&crate::agent_profile::ToolNarrowing {
                tools: Some(names),
                disallowed_tools: Vec::new(),
            }),
        );
        let mut names: Vec<_> = allowed.into_iter().flatten().collect();
        names.sort();
        self.session.tool_allowlist = Some(names);
        crate::tool::install_creation_ceiling(
            &self.session.id,
            self.session.tool_allowlist.as_deref(),
        );
        self.invalidate_sdk_tools();
        self.session.save_prepared()?;
        Ok(())
    }

    /// Set a persisted custom system prompt override (also used by ambient mode).
    /// When set, this replaces the normal system prompt entirely.
    pub fn set_system_prompt(&mut self, prompt: &str) {
        self.session.system_prompt = Some(prompt.to_string());
        self.persist_session_best_effort("system prompt override");
    }

    pub fn set_debug(&mut self, is_debug: bool) {
        self.session.set_debug(is_debug);
        if let Err(err) = self.session.save() {
            logging::error(&format!("Failed to persist debug session state: {}", err));
        }
    }

    /// Enable or disable memory features for this session.
    pub fn set_memory_enabled(&mut self, enabled: bool) {
        self.memory_enabled = enabled;
        if !enabled {
            crate::memory::clear_pending_memory(&self.session.id);
        }
    }

    /// Mark this session as an inline swarm worker. When enabled, the streaming
    /// loop publishes a throttled output tail to the global bus so a
    /// coordinator can render a live inline gallery viewport for it.
    pub fn set_inline_output_tap(&mut self, enabled: bool) {
        self.inline_output_tap = enabled;
    }

    /// Whether this session streams a public output tail to the bus. Owned
    /// workers retain a tail in every spawn mode so forced stops can still
    /// deliver recent output when transcript collection cannot finish.
    pub(crate) fn inline_output_tap(&self) -> bool {
        self.inline_output_tap || self.session.parent_id.is_some()
    }

    /// Publish the current rolling activity tail to the bus for the
    /// coordinator's inline gallery. No-op unless the inline tap is enabled.
    pub(crate) fn publish_inline_tail(&self) {
        if !self.inline_output_tap() {
            return;
        }
        crate::bus::Bus::global().publish(crate::bus::BusEvent::SwarmOutputTail(
            crate::bus::SwarmOutputTail {
                session_id: self.session.id.clone(),
                tail: self.inline_tail.render(),
            },
        ));
    }

    /// Check whether memory features are enabled for this session.
    pub fn memory_enabled(&self) -> bool {
        self.memory_enabled
    }

    /// Set the stdin request channel for interactive stdin forwarding
    pub fn set_stdin_request_tx(
        &mut self,
        tx: tokio::sync::mpsc::UnboundedSender<crate::tool::ClientInputRequest>,
    ) {
        self.stdin_request_tx = Some(tx);
    }

    pub(crate) fn invalidate_sdk_tools(&mut self) {
        self.mcp_late_register_resolved = false;
        self.locked_tools = None;
        self.cache_tracker.reset();
        self.kv_cache_monitor.reset();
    }

    pub(crate) async fn set_desktop_response_capability(&mut self, enabled: bool) {
        let was_enabled = self
            .registry
            .tool_names()
            .await
            .iter()
            .any(|n| n == "user_response");
        if was_enabled != enabled {
            self.registry.set_desktop_ui_enabled(enabled).await;
            self.invalidate_sdk_tools();
        }
    }

    /// Offer `ask_user` while a client that renders it is attached. A flag,
    /// not a registry query, so an unchanged capability costs no await.
    pub(crate) async fn set_ask_user_enabled(&mut self, enabled: bool) {
        if self.ask_user_enabled != enabled {
            self.ask_user_enabled = enabled;
            self.registry.set_ask_user_enabled(enabled).await;
            self.invalidate_sdk_tools();
        }
    }
}

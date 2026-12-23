// Purpose: Warm a provider with the static prompt and an unlocked tool snapshot.
// Invariants: Bind the workspace first and skip prewarming when the provider owns the loop.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/provider_prewarm.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/prompting.rs
// ├── crates/jcode-app-core/src/agent/stream_request_preparation.rs
// ├── crates/jcode-app-core/src/agent/turn_execution/tool_definitions.rs
// ├── crates/jcode-app-core/src/agent/turn_loops.rs
// ├── crates/jcode-base/src/provider/mod.rs
// └── crates/jcode-base/src/session.rs
use super::*;

impl Agent {
    /// Speculatively prewarm the provider while a newly created session is idle.
    ///
    /// This deliberately bypasses `tool_definitions`, whose cache lock is only
    /// appropriate once an actual turn starts. Late MCP registration or user
    /// customization can therefore still change the foreground tool snapshot;
    /// the provider is responsible for discarding an incompatible warmup.
    pub(crate) async fn prewarm_provider_idle(&self) {
        self.provider.set_session_id(&self.session.id);
        self.bind_provider_workspace();
        if self.provider.owns_agent_loop() {
            return;
        }
        let tools = self.tool_definitions_for_debug().await;
        let split_prompt = self.build_system_prompt_split(None);
        self.provider
            .prewarm(&tools, &split_prompt.static_part)
            .await;
    }
}

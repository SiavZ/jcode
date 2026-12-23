// Purpose: Set planning and SDK tool policy and validate provider support before inference.
// Invariants: Reject unsupported prompt and execution constraints before tools may run.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/planning.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/session_access.rs
// ├── crates/jcode-app-core/src/agent/turn_execution/session_options.rs
// ├── crates/jcode-app-core/src/tool/client_approval.rs
// ├── crates/jcode-app-core/src/tool/policy/mod.rs
// ├── crates/jcode-app-core/src/tool/sdk.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/agent/planning.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/session_restore.rs
// ├── crates/jcode-app-core/src/agent/turn_execution/entry.rs
// ├── crates/jcode-app-core/src/agent/turn_loops/driver.rs
// └── crates/jcode-app-core/src/agent/turn_streaming_mpsc/driver.rs
//! Persisted planning mode and pre-provider enforcement for Agent entry points.
//! Inbound: authenticated commands and turn execution. Outbound: Session metadata and Registry policy.
use super::*;
use crate::protocol::SessionToolConfig;
use crate::tool::policy::{self, SessionExecutionMode};

// ACP accepts user tasks only. The gateway's system field is a persisted override.
fn ensure_native_prompt_supported(config: &SessionToolConfig) -> Result<()> {
    anyhow::ensure!(
        config.system_prompt_append.is_none(),
        "unsupported_system_prompt_append: provider-owned agent loops cannot append session instructions"
    );
    Ok(())
}

impl Agent {
    pub(crate) fn configure_sdk_tools(
        &mut self,
        owner: &str,
        config: SessionToolConfig,
        sender: mpsc::UnboundedSender<ServerEvent>,
    ) -> Result<()> {
        if self.provider.owns_agent_loop() {
            ensure_native_prompt_supported(&config)?;
        }
        crate::tool::sdk::configure(self.session_id(), owner, config, sender)?;
        self.invalidate_sdk_tools();
        Ok(())
    }

    pub fn set_planning_mode(&mut self, enabled: bool) -> Result<()> {
        if enabled {
            anyhow::ensure!(
                !(self.provider.owns_agent_loop() || self.provider.handles_tools_internally())
                    || self.provider.enforces_planning_mode(),
                "unsupported_policy_enforcement: provider-owned tools cannot enforce planning mode"
            );
        }
        let outcome = self.session.set_planning_mode_persisted(enabled)?;
        if let Some(warning) = outcome.maintenance_warning() {
            crate::logging::warn(warning);
        }
        self.restore_execution_policy()?;
        Ok(())
    }

    pub(super) fn restore_execution_policy(&self) -> Result<()> {
        policy::set_session_execution_mode(
            &self.session.id,
            if self.session.planning_mode {
                SessionExecutionMode::Planning
            } else {
                SessionExecutionMode::Normal
            },
        )?;
        Ok(())
    }

    pub(super) fn ensure_execution_policy_supported(&self) -> Result<()> {
        self.restore_execution_policy()?;
        // The route may have changed since ConfigureTools was acknowledged.
        let owns_loop = self.provider.owns_agent_loop();
        if owns_loop && let Some(config) = crate::tool::sdk::config(self.session_id()) {
            ensure_native_prompt_supported(&config)?;
        }
        policy::ensure_provider_execution_supported(
            &self.session.id,
            owns_loop || self.provider.handles_tools_internally(),
            self.provider.enforces_planning_mode(),
        )
    }

    /// Planning and client approval for tools the provider runs itself.
    pub(super) async fn tool_approval_binding(&self) -> jcode_provider_core::ToolApprovalBinding {
        crate::tool::client_approval::binding(
            &self.session.id,
            self.session.planning_mode,
            self.provider.handles_tools_internally(),
        )
        .await
    }
}

impl Agent {
    pub(super) fn ensure_turn_policy_supported(&self) -> Result<()> {
        anyhow::ensure!(
            self.session.tool_allowlist.is_none()
                || !(self.provider.owns_agent_loop() || self.provider.handles_tools_internally()),
            "Restricted sessions require a provider that executes tools through Jcode"
        );
        self.ensure_execution_policy_supported()
    }
}

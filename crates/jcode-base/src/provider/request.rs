// Purpose: Identify shared catalogs, check runtime readiness, prewarm sessions and start unified or split completions.
// Invariants: Bind the session before dispatch. Preserve split system prompts and the provider-owned agent loop.
// Outbound module/file tree:
// crates/jcode-base/src/provider/request.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/accessors.rs
// ├── crates/jcode-base/src/provider/catalog_memo.rs
// ├── crates/jcode-base/src/provider/catalog_scheduler.rs
// ├── crates/jcode-base/src/provider/completion.rs
// ├── crates/jcode-base/src/provider/dispatch.rs
// ├── crates/jcode-base/src/provider/failover.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/multi_provider.rs
// ├── crates/jcode-base/src/provider/pricing.rs
// ├── crates/jcode-base/src/provider/runtime_identity.rs
// ├── crates/jcode-base/src/provider/startup.rs
// ├── crates/jcode-provider-core/src/lib.rs
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/provider/request.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/provider_impl.rs
// └── crates/jcode-base/src/provider/tests/runtime_delegation.rs
use super::*;

impl MultiProvider {
    pub(super) fn runtime_catalog_sharing_identity(&self) -> Option<String> {
        Some(format!(
            "{:?}",
            (
                "multiprovider-v1",
                self.routes_memo_key(),
                pricing::auth_pricing_generation(),
                catalog_generation(),
                self.display_name(),
            )
        ))
    }
    pub(super) async fn runtime_prewarm(&self, tools: &[ToolDefinition], system_static: &str) {
        if let Some(provider) = self.active_runtime_provider() {
            self.bind_provider_session(provider.as_ref());
            provider.prewarm(tools, system_static).await;
        }
    }

    pub(super) fn runtime_ensure_inference_ready(&self) -> Result<()> {
        // A deferred-auth slot still displays a default model. Reconcile the
        // selected runtime just as dispatch does, without choosing a fallback.
        if !self.provider_is_configured(self.active_provider()) {
            return Err(Self::missing_provider_error());
        }
        Ok(())
    }

    pub(super) async fn runtime_complete(
        &self,
        messages: &[Message],
        tools: &[ToolDefinition],
        system: &str,
        resume_session_id: Option<&str>,
    ) -> Result<EventStream> {
        if self.owns_agent_loop() {
            let provider = self
                .antigravity_provider()
                .context("Antigravity ACP runtime unavailable")?;
            self.bind_provider_session(provider.as_ref());
            return provider
                .complete(messages, &[], "", resume_session_id)
                .await;
        }
        self.complete_with_failover(
            messages,
            tools,
            CompletionMode::Unified { system },
            resume_session_id,
        )
        .await
    }

    /// Split system prompt completion - delegates to underlying provider for better caching
    pub(super) async fn runtime_complete_split(
        &self,
        messages: &[Message],
        tools: &[ToolDefinition],
        system_static: &str,
        system_dynamic: &str,
        resume_session_id: Option<&str>,
    ) -> Result<EventStream> {
        if self.owns_agent_loop() {
            let provider = self
                .antigravity_provider()
                .context("Antigravity ACP runtime unavailable")?;
            self.bind_provider_session(provider.as_ref());
            return provider
                .complete(messages, &[], "", resume_session_id)
                .await;
        }
        self.complete_with_failover(
            messages,
            tools,
            CompletionMode::Split {
                system_static,
                system_dynamic,
            },
            resume_session_id,
        )
        .await
    }
}

// Purpose: Expose provider handles, model catalogs, turn identity and effective context budgets.
// Invariants: Respect provider input limits and retain a stable usage identifier through continuations.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/provider.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/provider/accounts.rs
// ├── crates/jcode-app-core/src/agent/provider/selection.rs
// ├── crates/jcode-app-core/src/agent/provider/settings.rs
// ├── crates/jcode-app-core/src/agent/provider_metadata_tests.rs
// ├── crates/jcode-app-core/src/agent/status.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/model_usage.rs
// ├── crates/jcode-base/src/provider/copilot.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/agent/provider.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/messages/attempt_usage.rs
// ├── crates/jcode-app-core/src/agent/model_usage_tests.rs
// ├── crates/jcode-app-core/src/agent/provider/accounts.rs
// ├── crates/jcode-app-core/src/agent/provider/selection.rs
// ├── crates/jcode-app-core/src/agent/provider/settings.rs
// ├── crates/jcode-app-core/src/agent/provider_metadata_tests.rs
// ├── crates/jcode-app-core/src/agent/startup_accounts.rs
// ├── crates/jcode-app-core/src/agent/turn_history.rs
// ├── crates/jcode-app-core/src/agent/turn_loops/driver.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc/driver.rs
// ├── crates/jcode-app-core/src/server/available_models_cache.rs
// ├── crates/jcode-app-core/src/server/available_models_cache_tests.rs
// └── crates/jcode-app-core/src/server/comm_session.rs
//! Agent provider controls and session metadata adapters.
//!
//! Inbound tree: server client actions -> set_session_saved/rename_session_title.
//! Outbound tree: session::metadata persisted operations -> existing save/journal;
//! other provider controls below retain their own routing and persistence policies.
use super::*;

#[cfg(test)]
#[path = "provider_metadata_tests.rs"]
mod metadata_tests;

mod accounts;
mod selection;
mod settings;
impl Agent {
    pub fn set_premium_mode(&self, mode: crate::provider::copilot::PremiumMode) {
        self.provider.set_premium_mode(mode);
    }

    pub fn premium_mode(&self) -> crate::provider::copilot::PremiumMode {
        self.provider.premium_mode()
    }

    pub fn provider_fork(&self) -> Arc<dyn Provider> {
        self.provider.fork()
    }

    pub fn provider_handle(&self) -> Arc<dyn Provider> {
        Arc::clone(&self.provider)
    }

    pub fn available_models(&self) -> Vec<&'static str> {
        self.provider.available_models()
    }

    pub fn available_models_for_switching(&self) -> Vec<String> {
        self.provider.available_models_for_switching()
    }

    pub fn available_models_display(&self) -> Vec<String> {
        self.provider.available_models_display()
    }

    pub fn model_routes(&self) -> Vec<crate::provider::ModelRoute> {
        let mut routes = self.provider.model_routes();
        crate::model_usage::enrich_routes(&mut routes);
        routes
    }

    pub(super) fn begin_model_usage_turn(&mut self, message_id: &str) {
        self.session.model_usage_turn_id = Some(format!("{}:{}", self.session.id, message_id));
    }

    pub(super) fn model_usage_turn_id(&mut self) -> String {
        if let Some(id) = &self.session.model_usage_turn_id {
            return id.clone();
        }
        // Old sessions and direct loop callers have no durable anchor yet.
        // Internal reminders and tool-result rows do not start a logical turn.
        let message_id = self
            .session
            .visible_conversation_messages()
            .into_iter()
            .rev()
            .find(|message| {
                message.role == Role::User
                    && message.content.iter().any(|block| {
                        matches!(block, ContentBlock::Text { text, .. }
                    if !text.trim().is_empty() && !text.starts_with("[System reminder:"))
                            || matches!(
                                block,
                                ContentBlock::Image { .. } | ContentBlock::Video { .. }
                            )
                    })
            })
            .map(|message| message.id.clone())
            .unwrap_or_else(|| "initial".to_string());
        self.begin_model_usage_turn(&message_id);
        self.session.model_usage_turn_id.clone().unwrap()
    }

    pub fn model_catalog_snapshot(&self) -> jcode_provider_core::ModelCatalogSnapshot {
        jcode_provider_core::ModelCatalogSnapshot::new(
            Some(self.provider_name()),
            Some(self.provider_model()),
            self.available_models_display(),
            self.model_routes(),
        )
    }

    pub fn registry(&self) -> Registry {
        self.registry.clone()
    }

    pub(crate) fn registry_weak(&self) -> crate::tool::WeakRegistry {
        self.registry.downgrade()
    }

    pub async fn compaction_mode(&self) -> crate::config::CompactionMode {
        self.registry.compaction().read().await.mode()
    }

    pub async fn set_compaction_mode(&self, mode: crate::config::CompactionMode) -> Result<()> {
        let compaction = self.registry.compaction();
        let mut manager = compaction.write().await;
        manager.set_mode(mode);
        Ok(())
    }

    /// Resolve the current model window and live global/session ceiling.
    pub async fn effective_context_budget(&self) -> usize {
        let compaction = self.registry.compaction();
        let mut manager = compaction.write().await;
        manager.set_budget_for_provider(self.provider.input_token_limit(), self.provider.name());
        manager.token_budget()
    }

    pub(super) fn refresh_compaction_budget(&self) {
        let compaction = self.registry.compaction();
        match compaction.try_write() {
            Ok(mut manager) => manager
                .set_budget_for_provider(self.provider.input_token_limit(), self.provider.name()),
            Err(_) => crate::logging::warn(
                "Could not refresh compaction token budget after provider change: compaction manager is busy",
            ),
        }
    }

    /// The context window the server resolves for the active route.
    ///
    /// Sent to clients on `ModelChanged` so a remote panel does not have to
    /// derive it from its own inert provider, which carries no model catalog and
    /// therefore always answers the generic default.
    pub fn provider_context_window(&self) -> usize {
        self.provider.context_window()
    }

    #[cfg(test)]
    pub(crate) async fn compaction_token_budget(&self) -> usize {
        self.registry.compaction().read().await.token_budget()
    }

    pub fn provider_messages(&mut self) -> Vec<Message> {
        self.session.messages_for_provider()
    }

    pub(crate) fn enable_account_failover(&mut self) -> Result<()> {
        self.session.enable_account_failover(self.provider.as_ref())
    }
}

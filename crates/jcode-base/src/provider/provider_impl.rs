// Purpose: Implement the Provider interface by routing each operation to the matching session or runtime behavior.
// Invariants: Keep the trait signature and asynchronous contracts intact and route session and native tool callbacks through their owning runtime.
// Outbound module/file tree:
// crates/jcode-base/src/provider/provider_impl.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/accessors.rs
// ├── crates/jcode-base/src/provider/account_failover/session.rs
// ├── crates/jcode-base/src/provider/auth_change.rs
// ├── crates/jcode-base/src/provider/catalog_memo.rs
// ├── crates/jcode-base/src/provider/catalog_refresh.rs
// ├── crates/jcode-base/src/provider/compaction.rs
// ├── crates/jcode-base/src/provider/conversation_lifecycle.rs
// ├── crates/jcode-base/src/provider/dispatch.rs
// ├── crates/jcode-base/src/provider/failover.rs
// ├── crates/jcode-base/src/provider/fork.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/multi_provider.rs
// ├── crates/jcode-base/src/provider/profile_switch.rs
// ├── crates/jcode-base/src/provider/request.rs
// ├── crates/jcode-base/src/provider/route_switch.rs
// ├── crates/jcode-base/src/provider/runtime_catalog.rs
// ├── crates/jcode-base/src/provider/runtime_features.rs
// ├── crates/jcode-base/src/provider/runtime_identity.rs
// ├── crates/jcode-base/src/provider/runtime_options.rs
// ├── crates/jcode-base/src/provider/selection.rs
// ├── crates/jcode-base/src/provider/startup.rs
// ├── crates/jcode-base/src/provider/startup/bootstrap.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: async_trait [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/provider/provider_impl.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/tests/account_exhaustion.rs
// ├── crates/jcode-base/src/provider/tests/account_failover.rs
// ├── crates/jcode-base/src/provider/tests/account_rotation.rs
// ├── crates/jcode-base/src/provider/tests/account_routing_pool.rs
// ├── crates/jcode-base/src/provider/tests/automatic_reset.rs
// ├── crates/jcode-base/src/provider/tests/billing_failover.rs
// ├── crates/jcode-base/src/provider/tests/billing_siblings.rs
// ├── crates/jcode-base/src/provider/tests/external_auth_refresh.rs
// ├── crates/jcode-base/src/provider/tests/openai_credentials.rs
// ├── crates/jcode-base/src/provider/tests/pool_billing.rs
// ├── crates/jcode-base/src/provider/tests/pool_targets.rs
// └── crates/jcode-base/src/provider/tests/runtime_delegation.rs
use super::*;

impl Default for MultiProvider {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Provider for MultiProvider {
    fn set_working_dir(&self, dir: &std::path::Path) {
        if self.active_provider() == ActiveProvider::Antigravity
            && let Some(provider) = self.antigravity_provider()
        {
            provider.set_working_dir(dir);
        }
    }

    fn owns_agent_loop(&self) -> bool {
        self.active_provider() == ActiveProvider::Antigravity
            && self
                .antigravity_provider()
                .is_some_and(|provider| provider.owns_agent_loop())
    }

    fn set_session_id(&self, session_id: &str) {
        *self
            .session_id
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(session_id.to_owned());
    }

    fn catalog_sharing_identity(&self) -> Option<String> {
        self.runtime_catalog_sharing_identity()
    }

    async fn prewarm(&self, tools: &[ToolDefinition], system_static: &str) {
        self.runtime_prewarm(tools, system_static).await
    }

    fn ensure_inference_ready(&self) -> Result<()> {
        self.runtime_ensure_inference_ready()
    }

    async fn complete(
        &self,
        messages: &[Message],
        tools: &[ToolDefinition],
        system: &str,
        resume_session_id: Option<&str>,
    ) -> Result<EventStream> {
        self.runtime_complete(messages, tools, system, resume_session_id)
            .await
    }

    async fn complete_simple(&self, prompt: &str, system: &str) -> Result<String> {
        self.complete_simple_with_usage(prompt, system)
            .await
            .map(|(text, _)| text)
    }

    async fn complete_simple_with_usage(
        &self,
        prompt: &str,
        system: &str,
    ) -> Result<(String, jcode_provider_core::SimpleCompletionUsage)> {
        // CLI side calls must use its one-shot path, without the native agent loop.
        if self.active_provider() == ActiveProvider::ClaudeCode {
            let provider = self
                .claude_code_provider()
                .ok_or_else(|| anyhow!(dispatch::CLAUDE_CODE_UNAVAILABLE))?;
            self.bind_provider_session(provider.as_ref());
            return provider.complete_simple_with_usage(prompt, system).await;
        }
        jcode_provider_core::collect_simple_completion(self, prompt, system).await
    }

    /// Split system prompt completion - delegates to underlying provider for better caching
    async fn complete_split(
        &self,
        messages: &[Message],
        tools: &[ToolDefinition],
        system_static: &str,
        system_dynamic: &str,
        resume_session_id: Option<&str>,
    ) -> Result<EventStream> {
        self.runtime_complete_split(
            messages,
            tools,
            system_static,
            system_dynamic,
            resume_session_id,
        )
        .await
    }

    fn name(&self) -> &str {
        self.runtime_name()
    }

    fn display_name(&self) -> String {
        self.selected_display_name()
    }

    fn model(&self) -> String {
        self.runtime_model()
    }

    fn explicit_provider_pin_for_current_model(&self) -> Option<String> {
        matches!(self.active_provider(), ActiveProvider::OpenRouter)
            .then(|| self.active_openrouter_execution_provider())
            .flatten()
            .and_then(|provider| provider.explicit_provider_pin_for_current_model())
    }

    fn active_resolved_credential(&self) -> Option<jcode_provider_core::ResolvedCredential> {
        self.resolved_active_credential()
    }

    fn account_pin(&self, kind: AccountProviderKind) -> Option<AccountPin> {
        self.account_runtime(kind)
            .and_then(|provider| provider.account_pin(kind))
    }

    fn set_account_pin(&self, kind: AccountProviderKind, pin: Option<AccountPin>) -> Result<()> {
        self.runtime_set_account_pin(kind, pin)
    }

    fn resolved_account_label(&self, kind: AccountProviderKind) -> Option<String> {
        self.account_runtime(kind)
            .and_then(|provider| provider.resolved_account_label(kind))
    }

    fn set_account_failover(&self, enabled: Option<bool>) {
        self.account_failover.set_enabled(enabled);
    }

    fn account_failover_home(&self, kind: AccountProviderKind) -> Option<AccountPin> {
        self.account_failover.home(kind)
    }

    fn set_account_failover_home(&self, kind: AccountProviderKind, home: Option<AccountPin>) {
        self.account_failover.set_home(kind, home);
    }

    fn return_account_home_if_reset(&self) -> Vec<AccountProviderKind> {
        self.return_home_if_reset()
    }

    fn credential_mode(&self) -> CredentialMode {
        self.runtime_credential_mode()
    }

    fn set_credential_mode(&self, mode: CredentialMode) -> Result<()> {
        self.runtime_set_credential_mode(mode)
    }

    fn oauth_account_label(&self) -> Option<String> {
        self.selected_account_for_provider(self.active_provider())
    }

    fn serving_oauth_account_label(&self) -> Option<String> {
        self.runtime_serving_oauth_account_label()
    }

    fn active_oauth_account_email(&self) -> Option<String> {
        self.runtime_active_oauth_account_email()
    }

    fn set_oauth_account(&self, label: Option<&str>) -> Result<()> {
        self.runtime_set_oauth_account(label)
    }

    fn active_explicit_credential(&self) -> Option<jcode_provider_core::ResolvedCredential> {
        self.runtime_active_explicit_credential()
    }

    fn supports_video_input(&self) -> bool {
        self.runtime_supports_video_input()
    }

    fn supports_image_input(&self) -> bool {
        self.runtime_supports_image_input()
    }

    fn supports_deferred_tools(&self) -> bool {
        self.runtime_supports_deferred_tools()
    }

    fn set_model(&self, model: &str) -> Result<()> {
        self.switch_model(model)
    }

    fn set_route_selection(&self, selection: &RouteSelection) -> Result<()> {
        self.apply_route_selection(selection)
    }

    fn set_onboarding_route(&self, selection: &RouteSelection) -> Result<()> {
        self.apply_onboarding_route(selection)
    }

    fn automatic_model_fallback(&self) -> bool {
        self.runtime_automatic_model_fallback()
    }

    fn set_automatic_model_fallback_for(&self, model: &str, method: Option<&str>) {
        self.runtime_set_automatic_model_fallback_for(model, method);
    }

    fn available_models(&self) -> Vec<&'static str> {
        let mut models = Vec::new();
        models.extend_from_slice(ALL_CLAUDE_MODELS);
        models.extend_from_slice(ALL_OPENAI_MODELS);
        models
    }

    fn available_models_for_switching(&self) -> Vec<String> {
        self.runtime_available_models_for_switching()
    }

    fn available_models_display(&self) -> Vec<String> {
        self.fresh_routes_memo_entry().listable_models.clone()
    }

    fn available_providers_for_model(&self, model: &str) -> Vec<String> {
        self.runtime_available_providers_for_model(model)
    }

    fn provider_details_for_model(&self, model: &str) -> Vec<(String, String)> {
        self.runtime_provider_details_for_model(model)
    }

    fn preferred_provider(&self) -> Option<String> {
        self.runtime_preferred_provider()
    }

    fn model_catalog_snapshot(&self) -> jcode_provider_core::ModelCatalogSnapshot {
        self.runtime_model_catalog_snapshot()
    }

    fn model_routes(&self) -> Vec<ModelRoute> {
        self.fresh_routes_memo_entry().routes.clone()
    }

    fn model_capabilities_need_refresh(&self) -> bool {
        matches!(self.active_provider(), ActiveProvider::OpenAI)
            && self
                .openai_provider()
                .is_some_and(|provider| provider.model_capabilities_need_refresh())
    }

    async fn prefetch_models(&self) -> Result<()> {
        self.refresh_catalogs(false).await
    }

    async fn refresh_model_catalog(&self) -> Result<ModelCatalogRefreshSummary> {
        self.runtime_refresh_model_catalog().await
    }

    fn on_auth_changed(&self) {
        self.handle_auth_changed(false);
    }

    fn on_auth_changed_preserve_current_provider(&self) {
        self.handle_auth_changed(true);
    }

    fn auth_model_refresh_pending(&self) -> bool {
        self.post_auth_refreshes_pending
            .load(std::sync::atomic::Ordering::Acquire)
            > 0
    }

    async fn invalidate_credentials(&self) {
        self.runtime_invalidate_credentials().await
    }

    fn handles_tools_internally(&self) -> bool {
        self.runtime_handles_tools_internally()
    }

    fn uses_own_system_prompt(&self) -> bool {
        self.active_provider() == ActiveProvider::ClaudeCode
            && self
                .claude_code_provider()
                .is_some_and(|p| p.uses_own_system_prompt())
    }

    fn reasoning_effort(&self) -> Option<String> {
        self.runtime_reasoning_effort()
    }

    fn set_reasoning_effort(&self, effort: &str) -> Result<()> {
        self.runtime_set_reasoning_effort(effort)
    }

    fn available_efforts(&self) -> Vec<&'static str> {
        self.runtime_available_efforts()
    }

    fn model_metadata(&self, model: &str) -> Option<jcode_provider_core::ModelMetadata> {
        self.active_runtime_provider()?.model_metadata(model)
    }

    fn input_token_limit(&self) -> usize {
        self.runtime_input_token_limit()
    }

    fn service_tier(&self) -> Option<String> {
        self.runtime_service_tier()
    }

    fn set_service_tier(&self, service_tier: &str) -> Result<()> {
        self.runtime_set_service_tier(service_tier)
    }

    fn available_service_tiers(&self) -> Vec<&'static str> {
        self.runtime_available_service_tiers()
    }

    fn native_compaction_mode(&self) -> Option<String> {
        self.runtime_native_compaction_mode()
    }

    fn native_compaction_threshold_tokens(&self) -> Option<usize> {
        self.runtime_native_compaction_threshold_tokens()
    }

    fn transport(&self) -> Option<String> {
        match self.active_provider() {
            ActiveProvider::OpenAI => self.openai_provider().and_then(|o| o.transport()),
            _ => None,
        }
    }

    fn set_transport(&self, transport: &str) -> Result<()> {
        self.runtime_set_transport(transport)
    }

    fn available_transports(&self) -> Vec<&'static str> {
        self.runtime_available_transports()
    }

    fn supports_compaction(&self) -> bool {
        self.runtime_supports_compaction()
    }

    fn uses_jcode_compaction(&self) -> bool {
        self.runtime_uses_jcode_compaction()
    }

    async fn native_compact(
        &self,
        messages: &[Message],
        existing_summary_text: Option<&str>,
        existing_openai_encrypted_content: Option<&str>,
    ) -> Result<NativeCompactionResult> {
        self.compact_active_runtime(
            messages,
            existing_summary_text,
            existing_openai_encrypted_content,
        )
        .await
    }

    fn set_premium_mode(&self, mode: PremiumMode) {
        if let Some(copilot) = self.copilot_provider() {
            copilot.set_premium_mode(mode);
        }
    }

    fn premium_mode(&self) -> PremiumMode {
        if let Some(copilot) = self.copilot_provider() {
            copilot.premium_mode()
        } else {
            PremiumMode::Normal
        }
    }

    fn drain_startup_notices(&self) -> Vec<String> {
        self.runtime_drain_startup_notices()
    }

    fn context_window(&self) -> usize {
        self.runtime_context_window()
    }

    fn fork(&self) -> Arc<dyn Provider> {
        self.fork_current_session()
    }

    fn fork_for_new_session(&self) -> Arc<dyn Provider> {
        self.fork_fresh_session()
    }

    fn bind_session(&self, session_id: &str) {
        self.bind_existing_claude_session(session_id);
    }

    fn bind_session_context(&self, context: &jcode_provider_core::SessionLaunchContext) {
        if let Some(provider) = self.claude_code_provider() {
            provider.bind_session_context(context);
        }
    }

    fn bind_tool_approval(&self, binding: jcode_provider_core::ToolApprovalBinding) {
        if let Some(provider) = self.claude_code_provider() {
            provider.bind_tool_approval(binding);
        }
    }

    fn enforces_planning_mode(&self) -> bool {
        self.active_runtime_provider()
            .is_some_and(|p| p.enforces_planning_mode())
    }

    fn offers_todo_tool(&self) -> bool {
        self.active_runtime_provider()
            .is_none_or(|p| p.offers_todo_tool())
    }

    async fn native_tasks(&self) -> Result<Vec<jcode_provider_core::ProviderTask>> {
        match self.active_runtime_provider() {
            Some(provider) => provider.native_tasks().await,
            None => Ok(Vec::new()),
        }
    }

    async fn stop_native_task(&self, task_id: &str, run_id: &str) -> Result<()> {
        self.active_runtime_provider()
            .ok_or_else(|| anyhow!("Active provider is unavailable"))?
            .stop_native_task(task_id, run_id)
            .await
    }

    fn is_stale_wake(&self, text: &str) -> bool {
        self.runtime_is_stale_wake(text)
    }

    async fn reset_conversation_state(&self) -> Result<()> {
        self.reset_existing_conversation_state().await
    }

    fn set_host_tool_executor_available(&self, available: bool) {
        if let Some(provider) = self.claude_code_provider() {
            provider.set_host_tool_executor_available(available);
        }
    }

    fn native_result_sender(&self) -> Option<NativeToolResultSender> {
        self.runtime_native_result_sender()
    }

    fn switch_active_provider_to(&self, provider: &str) -> Result<()> {
        let target = Self::parse_provider_hint(provider)
            .ok_or_else(|| anyhow::anyhow!("Unknown provider `{}`", provider))?;
        if !self.provider_is_configured(target) {
            anyhow::bail!(
                "Provider `{}` is not configured in this session",
                Self::provider_key(target)
            );
        }
        self.set_active_provider(target);
        Ok(())
    }
}

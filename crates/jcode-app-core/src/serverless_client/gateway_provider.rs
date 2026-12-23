// Purpose: Implement the provider interface for gateway and local inference routes.
// Invariants: Preserve fork isolation, account intent and the distinction between cached and forced catalog refresh.
// Outbound module/file tree:
// crates/jcode-app-core/src/serverless_client/gateway_provider.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/serverless_client/completion.rs
// ├── crates/jcode-app-core/src/serverless_client/credential_lifecycle.rs
// ├── crates/jcode-app-core/src/serverless_client/exact_route.rs
// ├── crates/jcode-app-core/src/serverless_client/exec_worker.rs
// ├── crates/jcode-app-core/src/serverless_client/live_relay.rs
// ├── crates/jcode-app-core/src/serverless_client/mobile_relay.rs
// ├── crates/jcode-app-core/src/serverless_client/routing_catalog.rs
// ├── crates/jcode-app-core/src/serverless_client/routing_catalog/refresh.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: async_trait [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/serverless_client/gateway_provider.rs
// ├── crates/jcode-app-core/examples/serverless_parity_acceptance.rs
// ├── crates/jcode-app-core/src/serverless_client.rs
// ├── crates/jcode-app-core/src/serverless_client/conversation/tests.rs
// ├── crates/jcode-app-core/src/serverless_client/exact_route/tests.rs
// ├── crates/jcode-app-core/src/serverless_client/exact_route/tests/receipts.rs
// └── crates/jcode-app-core/src/serverless_client/exec_worker_part_01.rs
use super::*;

#[async_trait::async_trait]
impl crate::provider::Provider for ServerlessGatewayProvider {
    fn supports_video_input(&self) -> bool {
        if let Some(local) = &self.inference {
            return local.supports_video_input();
        }
        let selection = self.selection.lock().unwrap_or_else(|e| e.into_inner());
        selection.provider == "openai"
            && selection
                .route
                .as_ref()
                .is_none_or(|route| crate::message::video::astra(&route.model))
    }

    /// A login added or replaced a local account: push the new snapshot to the
    /// cloud vault now so the next turn does not hit a stale vault.
    fn on_auth_changed(&self) {
        if mobile_relay::read_only() {
            return;
        }
        if let Some(local) = &self.inference {
            return local.on_auth_changed();
        }
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let gateway_url = self.gateway_url.clone();
        let provider = self.lock_selection().provider.clone();
        handle.spawn(async move {
            if let Err(error) = reupload_local_vault(&gateway_url, &provider, None).await {
                crate::logging::warn(&format!(
                    "serverless: vault re-upload after login failed: {error:#}"
                ));
            }
        });
    }

    async fn complete(
        &self,
        messages: &[crate::message::Message],
        tools: &[crate::message::ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<crate::provider::EventStream> {
        self.complete_turn(messages, tools, _system).await
    }

    fn set_session_id(&self, session_id: &str) {
        if let Some(local) = &self.inference {
            local.set_session_id(session_id);
        }
        // /clear and restore can reuse the provider. Preserve the user's
        // selected route but never carry a different session's receipt.
        if self.execution.set_session_id(session_id) {
            self.lock_serving().reset();
        }
    }

    fn set_soft_interrupt_queue(&self, queue: jcode_agent_runtime::SoftInterruptQueue) {
        *self.interrupts.lock().unwrap_or_else(|e| e.into_inner()) = Some(queue);
    }

    fn set_working_dir(&self, dir: &std::path::Path) {
        if let Some(local) = &self.inference {
            local.set_working_dir(dir);
        }
        self.execution.set_working_dir(dir);
    }

    fn owns_agent_loop(&self) -> bool {
        true
    }

    fn relays_remote_agent_activity(&self) -> bool {
        true
    }

    fn take_relayed_tool_images(
        &self,
        call: &crate::message::ToolCall,
        receipt: &str,
    ) -> Vec<crate::tool::ToolImage> {
        self.execution.take_images(call, receipt)
    }

    fn name(&self) -> &str {
        "serverless"
    }

    fn execution_machine(&self) -> Option<String> {
        self.execution.machine()
    }

    fn model(&self) -> String {
        if let Some(local) = &self.inference {
            return local.model();
        }
        let host = self
            .gateway_url
            .strip_prefix("https://")
            .or_else(|| self.gateway_url.strip_prefix("http://"))
            .unwrap_or(&self.gateway_url);
        let selection = self.lock_selection();
        selection
            .route
            .as_ref()
            .map(|route| route.model.clone())
            .unwrap_or_else(|| format!("{} ({host})", selection.provider))
    }

    fn serving_model(&self) -> Option<String> {
        // A bound provider may also be serving other sessions or swarm forks.
        // Only this call's consumed observation can identify its response.
        self.lock_serving().model.clone()
    }

    fn serving_auth_method(&self) -> Option<jcode_provider_core::ServingAuth> {
        self.lock_serving().auth_method
    }

    fn serving_provider(&self) -> Option<String> {
        if let Some(local) = &self.inference {
            return Some(local.display_name());
        }
        let selected = self.lock_selection();
        matches!(selected.provider.as_str(), "openai" | "anthropic")
            .then(|| selected.provider.clone())
    }

    fn set_model(&self, model: &str) -> anyhow::Result<()> {
        if let Some(local) = &self.inference {
            local.set_model(model)?;
            self.lock_serving().reset();
            return Ok(());
        }
        let mut selection = self.lock_selection();
        let next = selection.select(model, &self.gateway_url)?;
        if selection.provider != next.provider
            || selection.route != next.route
            || selection.allow_account_failover != next.allow_account_failover
            || selection.allow_model_fallback != next.allow_model_fallback
        {
            self.lock_serving().reset();
        }
        *selection = next;
        Ok(())
    }

    fn set_route_selection(&self, route: &crate::provider::RouteSelection) -> Result<()> {
        if let Some(local) = &self.inference {
            return local.set_route_selection(route);
        }
        anyhow::ensure!(
            matches!(
                route.runtime_key,
                jcode_provider_core::RuntimeKey::ClaudeOAuth
                    | jcode_provider_core::RuntimeKey::AnthropicApiKey
                    | jcode_provider_core::RuntimeKey::OpenAIOAuth
                    | jcode_provider_core::RuntimeKey::OpenAIApiKey
            ),
            "Unsupported serverless runtime route"
        );
        self.set_model(&route.routed_model_spec())
    }

    fn credential_mode(&self) -> jcode_provider_core::CredentialMode {
        self.inference
            .as_ref()
            .map_or(jcode_provider_core::CredentialMode::Auto, |p| {
                p.credential_mode()
            })
    }

    fn set_credential_mode(&self, mode: jcode_provider_core::CredentialMode) -> Result<()> {
        self.inference
            .as_ref()
            .context("Select a cloud credential through an explicit model route")?
            .set_credential_mode(mode)
    }

    fn reload_credentials(&self) {
        if let Some(local) = &self.inference {
            local.reload_credentials();
        }
    }

    fn account_pin(
        &self,
        kind: jcode_provider_core::AccountProviderKind,
    ) -> Option<jcode_provider_core::AccountPin> {
        self.inference.as_ref().and_then(|p| p.account_pin(kind))
    }

    fn set_account_pin(
        &self,
        kind: jcode_provider_core::AccountProviderKind,
        pin: Option<jcode_provider_core::AccountPin>,
    ) -> Result<()> {
        self.inference
            .as_ref()
            .context("Select a cloud account through an explicit model route")?
            .set_account_pin(kind, pin)
    }

    fn resolved_account_label(
        &self,
        kind: jcode_provider_core::AccountProviderKind,
    ) -> Option<String> {
        self.inference
            .as_ref()
            .and_then(|p| p.resolved_account_label(kind))
    }

    fn set_account_failover(&self, enabled: Option<bool>) {
        if let Some(local) = &self.inference {
            local.set_account_failover(enabled);
        } else if let Some(enabled) = enabled {
            self.selection
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .allow_account_failover = enabled;
        }
    }

    fn account_failover_home(
        &self,
        kind: jcode_provider_core::AccountProviderKind,
    ) -> Option<jcode_provider_core::AccountPin> {
        self.inference
            .as_ref()
            .and_then(|p| p.account_failover_home(kind))
    }

    fn set_account_failover_home(
        &self,
        kind: jcode_provider_core::AccountProviderKind,
        home: Option<jcode_provider_core::AccountPin>,
    ) {
        if let Some(local) = &self.inference {
            local.set_account_failover_home(kind, home);
        }
    }

    fn return_account_home_if_reset(&self) -> Vec<jcode_provider_core::AccountProviderKind> {
        self.inference
            .as_ref()
            .map_or_else(Vec::new, |p| p.return_account_home_if_reset())
    }

    fn set_onboarding_route(&self, selection: &crate::provider::RouteSelection) -> Result<()> {
        if let Some(local) = &self.inference {
            // Routing through set_model would pin the login-time default before
            // the worker has finished discovering models for this account.
            local.set_onboarding_route(selection)?;
            self.lock_serving().reset();
        } else {
            self.set_route_selection(selection)?;
            self.set_automatic_model_fallback_for(&selection.model, Some(&selection.api_method));
        }
        Ok(())
    }

    fn oauth_account_label(&self) -> Option<String> {
        if let Some(local) = &self.inference {
            return local.oauth_account_label();
        }
        self.lock_selection().account_label()
    }

    fn serving_account_key(&self) -> Option<String> {
        if let Some(local) = &self.inference {
            return local.serving_account_key();
        }
        self.lock_serving().account.clone()
    }

    /// The cloud may fail over to another vault account, so report the one
    /// that actually served the last turn rather than the local active login.
    fn serving_oauth_account_label(&self) -> Option<String> {
        if let Some(local) = &self.inference {
            return local.serving_oauth_account_label();
        }
        let served = self.serving_account_key();
        match served.as_deref().and_then(served_oauth_label) {
            Some(label) => Some(label),
            None if served.is_some() || self.lock_serving().started => None,
            None => self.oauth_account_label(),
        }
    }

    fn active_route_api_method(&self) -> Option<String> {
        if let Some(local) = &self.inference {
            return local.active_route_api_method();
        }
        self.lock_selection()
            .route
            .as_ref()
            .and_then(|route| route.api_method.clone())
    }

    fn automatic_account_failover(&self) -> bool {
        self.inference.is_none() && self.lock_selection().allow_account_failover
    }

    fn automatic_model_fallback(&self) -> bool {
        if let Some(local) = &self.inference {
            return local.automatic_model_fallback();
        }
        self.lock_selection().allow_model_fallback
    }

    fn set_automatic_model_fallback_for(&self, model: &str, method: Option<&str>) {
        if let Some(local) = &self.inference {
            return local.set_automatic_model_fallback_for(model, method);
        }
        let mut selected = self.lock_selection();
        if selected
            .route
            .as_ref()
            .is_some_and(|r| r.model == model && r.api_method.as_deref() == method)
        {
            selected.allow_model_fallback = true;
        }
    }

    fn set_account_failover_for(&self, model: &str, method: &str, enabled: bool) -> bool {
        if self.inference.is_some() {
            return false;
        }
        let mut selected = self.lock_selection();
        if !selected.route.as_ref().is_some_and(|route| {
            route.model == model && route.api_method.as_deref() == Some(method)
        }) {
            return false;
        }
        selected.allow_account_failover = enabled;
        true
    }

    fn reasoning_effort(&self) -> Option<String> {
        if let Some(local) = &self.inference {
            return local.reasoning_effort();
        }
        self.lock_selection().effective_effort()
    }

    fn set_reasoning_effort(&self, effort: &str) -> Result<()> {
        if let Some(local) = &self.inference {
            return local.set_reasoning_effort(effort);
        }
        let normalized = effort.trim().to_ascii_lowercase();
        let mut selection = self.lock_selection();
        let levels = selection.available_efforts();
        anyhow::ensure!(
            levels.contains(&normalized.as_str()),
            "Invalid reasoning effort '{effort}'. Available: {}",
            levels.join(", ")
        );
        selection.reasoning_effort = Some(normalized);
        Ok(())
    }

    fn available_efforts(&self) -> Vec<&'static str> {
        if let Some(local) = &self.inference {
            return local.available_efforts();
        }
        self.lock_selection().available_efforts()
    }

    fn active_explicit_credential(&self) -> Option<jcode_provider_core::ResolvedCredential> {
        if let Some(local) = &self.inference {
            return local.active_explicit_credential();
        }
        self.lock_selection().explicit_credential()
    }

    fn active_resolved_credential(&self) -> Option<jcode_provider_core::ResolvedCredential> {
        if let Some(local) = &self.inference {
            return local.active_resolved_credential();
        }
        use jcode_provider_core::ResolvedCredential;
        match self.serving_account_key().as_deref() {
            Some("anthropic-api" | "openai-api") => Some(ResolvedCredential::ApiKey),
            Some(key) if matches!(key.split(':').next(), Some("claude" | "openai")) => {
                Some(ResolvedCredential::Oauth)
            }
            Some(_) => None,
            None if self.lock_serving().started => None,
            None => self.active_explicit_credential(),
        }
    }

    fn available_models_display(&self) -> Vec<String> {
        if let Some(local) = &self.inference {
            return local.available_models_display();
        }
        let mut seen = std::collections::HashSet::new();
        self.model_routes()
            .into_iter()
            .map(|route| route.model)
            .filter(|model| seen.insert(model.clone()))
            .collect()
    }

    fn model_routes(&self) -> Vec<crate::provider::ModelRoute> {
        if let Some(local) = &self.inference {
            return local.model_routes();
        }
        if mobile_relay::read_only() {
            return mobile_relay::routes();
        }
        routing_catalog::routes(&Self::vault_provider_keys())
    }

    async fn prefetch_models(&self) -> Result<()> {
        if let Some(local) = &self.inference {
            return local.prefetch_models().await;
        }
        routing_catalog::refresh(&Self::vault_provider_keys(), false).await
    }

    async fn refresh_model_catalog(&self) -> Result<crate::provider::ModelCatalogRefreshSummary> {
        if let Some(local) = &self.inference {
            return local.refresh_model_catalog().await;
        }
        let before_models = self.available_models_display();
        let before_routes = self.model_routes();
        routing_catalog::refresh(&Self::vault_provider_keys(), true).await?;
        Ok(crate::provider::summarize_model_catalog_refresh(
            before_models,
            self.available_models_display(),
            before_routes,
            self.model_routes(),
        ))
    }

    fn fork(&self) -> std::sync::Arc<dyn crate::provider::Provider> {
        std::sync::Arc::new(Self {
            gateway_url: self.gateway_url.clone(),
            grant: self.grant.clone(),
            inference: self.inference.as_ref().map(|p| p.fork()),
            grant_lifecycle: self.grant_lifecycle.clone(),
            selection: std::sync::Mutex::new(self.lock_selection().clone()),
            serving: Default::default(),
            interrupts: Default::default(),
            execution: self.execution.fork(),
        })
    }
}

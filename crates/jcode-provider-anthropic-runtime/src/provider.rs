// Purpose: Expose model, effort, service tier, account binding, fork and completion operations to the provider registry.
// Invariants: Fork independent mutable selection state and preserve each tenant snapshot and account pin.
// Outbound module/file tree:
// crates/jcode-provider-anthropic-runtime/src/provider.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-anthropic-runtime/src/catalog.rs
// ├── crates/jcode-provider-anthropic-runtime/src/context_window.rs
// ├── crates/jcode-provider-anthropic-runtime/src/credentials.rs
// ├── crates/jcode-provider-anthropic-runtime/src/effort.rs
// ├── crates/jcode-provider-anthropic-runtime/src/lib.rs
// ├── crates/jcode-provider-anthropic-runtime/src/messages.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: async_trait [runtime]
// ├── external: claude [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-anthropic-runtime/src/provider.rs
// ├── crates/jcode-provider-anthropic-runtime/src/account_binding_tests.rs
// ├── crates/jcode-provider-anthropic-runtime/src/account_failover_tests/wire.rs
// ├── crates/jcode-provider-anthropic-runtime/src/anthropic_tests.rs
// ├── crates/jcode-provider-anthropic-runtime/src/anthropic_tests/accounts.rs
// ├── crates/jcode-provider-anthropic-runtime/src/anthropic_tests/models.rs
// ├── crates/jcode-provider-anthropic-runtime/src/anthropic_tests/quota.rs
// ├── crates/jcode-provider-anthropic-runtime/src/anthropic_tests/reasoning_tests.rs
// ├── crates/jcode-provider-anthropic-runtime/src/anthropic_tests/stream.rs
// ├── crates/jcode-provider-anthropic-runtime/src/anthropic_tests/thinking.rs
// ├── crates/jcode-provider-anthropic-runtime/src/anthropic_tests_additional_tests.rs
// ├── crates/jcode-provider-anthropic-runtime/src/context_window.rs
// ├── crates/jcode-provider-anthropic-runtime/src/lib.rs
// ├── crates/jcode-provider-anthropic-runtime/src/message_cases_1_tests.rs
// ├── crates/jcode-provider-anthropic-runtime/src/tenant_native_tests.rs
// ├── crates/jcode-provider-anthropic-runtime/src/tenant_tests.rs
// └── crates/jcode-provider-anthropic-runtime/tests/tenant_wire.rs
use super::*;

impl AnthropicProvider {
    /// Independent copy for a new session: same settings, same pin value,
    /// but its own pin and credential cache.
    pub(super) fn fork_concrete(&self) -> Self {
        Self {
            tenant: self.tenant.clone(),
            client: self.client.clone(),
            model: Arc::new(std::sync::RwLock::new(
                self.model
                    .read()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .clone(),
            )),
            reasoning_effort: Arc::new(std::sync::RwLock::new(self.stored_reasoning_effort())),
            service_tier: Arc::new(std::sync::RwLock::new(self.service_tier())),
            credentials: Arc::new(RwLock::new(None)),
            account_pin: self.account_pin.fork(),
            credential_mode: Arc::new(RwLock::new(self.credential_mode_snapshot())),
            request_credential: Arc::new(AtomicU8::new(0)),
            max_tokens_override: self.max_tokens_override,
            oauth_session_id: self.oauth_session_id.clone(),
            oauth_preflight_done: Arc::new(AtomicBool::new(
                self.oauth_preflight_done.load(Ordering::Relaxed),
            )),
            direct_transport: DirectTransportConfig {
                tenant_model_fallback: Arc::new(AtomicBool::new(
                    self.direct_transport
                        .tenant_model_fallback
                        .load(Ordering::Acquire),
                )),
                ..self.direct_transport.clone()
            },
            profile_api_key: self.profile_api_key.clone(),
            profile_login: self.profile_login.clone(),
            profile_models: self.profile_models.clone(),
            profile_name: self.profile_name.clone(),
        }
    }
}

#[async_trait]
impl Provider for AnthropicProvider {
    async fn complete(
        &self,
        messages: &[Message],
        tools: &[ToolDefinition],
        system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<EventStream> {
        self.complete_messages(messages, tools, system, None).await
    }

    fn model(&self) -> String {
        self.model
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    fn credential_mode(&self) -> jcode_provider_core::CredentialMode {
        self.credential_mode_snapshot()
    }

    fn active_resolved_credential(&self) -> Option<jcode_provider_core::ResolvedCredential> {
        use jcode_provider_core::ResolvedCredential;
        match self.credential_mode_snapshot() {
            AnthropicCredentialMode::OAuth => Some(ResolvedCredential::Oauth),
            AnthropicCredentialMode::ApiKey => Some(ResolvedCredential::ApiKey),
            AnthropicCredentialMode::Auto => {
                match self.request_credential.load(Ordering::Acquire) {
                    1 => Some(ResolvedCredential::Oauth),
                    2 => Some(ResolvedCredential::ApiKey),
                    _ => None,
                }
            }
        }
    }

    /// Saved-account binding (model picker `claude-oauth@label` routes) is the
    /// same per-window pin `/accounts switch` and failover use.
    fn set_oauth_account(&self, label: Option<&str>) -> Result<()> {
        anyhow::ensure!(self.tenant.is_none(), "tenant account is vault-managed");
        let pin = match label {
            Some(label) => Some(auth::claude::pin_for_label(label)?),
            None => None,
        };
        self.set_account_pin(AccountProviderKind::Claude, pin)?;
        self.request_credential.store(0, Ordering::Release);
        self.oauth_preflight_done.store(false, Ordering::Release);
        Ok(())
    }

    fn oauth_account_label(&self) -> Option<String> {
        self.pinned_oauth_label()
    }

    /// Saved login this runtime actually serves for display and usage
    /// attribution. Unlike [`Self::oauth_account_label`], an unbound OAuth
    /// session still resolves the login it loaded (pin -> stored default), so
    /// the info panel can attribute the daemon's per-account usage snapshot
    /// to this window instead of rendering nothing. Mirrors the [OI] runtime.
    fn serving_oauth_account_label(&self) -> Option<String> {
        if self.active_resolved_credential()
            == Some(jcode_provider_core::ResolvedCredential::ApiKey)
        {
            return None;
        }
        if let Some(label) = self.oauth_account_label() {
            return Some(label);
        }
        self.resolved_claude_label()
    }

    fn active_oauth_account_email(&self) -> Option<String> {
        if self.tenant.is_some() {
            return None;
        }
        if self.active_resolved_credential() != Some(jcode_provider_core::ResolvedCredential::Oauth)
        {
            return None;
        }
        let cached = match self.credentials.try_read() {
            Ok(cached) => cached,
            Err(error) => {
                jcode_base::logging::debug(&format!(
                    "Anthropic account identity deferred while credentials are in use: {error}"
                ));
                return None;
            }
        };
        let accounts = match auth::claude::list_accounts() {
            Ok(accounts) => accounts,
            Err(error) => {
                jcode_base::logging::warn(&format!(
                    "Cannot read Anthropic OAuth account identities: {error:#}"
                ));
                return None;
            }
        };
        let Some(cached) = cached.as_ref() else {
            // Binding an account clears the token cache until the next request.
            // The explicit binding still names the exact account that will
            // serve, so a just-switched route can show its identity at once.
            // An unbound runtime stays unknown: never guess the global account.
            let label = self.oauth_account_label()?;
            return accounts
                .into_iter()
                .find(|account| account.label == label)
                .and_then(|account| account.email);
        };
        accounts.into_iter().find_map(|account| {
            let matches = (!cached.access_token.is_empty()
                && account.access == cached.access_token)
                || (!cached.refresh_token.is_empty() && account.refresh == cached.refresh_token);
            matches.then_some(account.email).flatten()
        })
    }

    fn set_credential_mode(&self, mode: jcode_provider_core::CredentialMode) -> Result<()> {
        AnthropicProvider::set_credential_mode(self, mode)
    }

    fn set_model(&self, model: &str) -> Result<()> {
        // Native-1M models (Opus 4.8/4.7) no longer carry a redundant `[1m]`
        // alias. Gracefully migrate a stale `<model>[1m]` id (from old config or
        // a restored session) to its canonical form, since the suffix is a no-op
        // for these models.
        let model: &str = if is_1m_model(model)
            && matches!(
                jcode_provider_core::anthropic_context_mode(model),
                jcode_provider_core::AnthropicContextMode::Native1M
            ) {
            strip_1m_suffix(model)
        } else {
            model
        };
        if self.tenant.is_none()
            && !self
                .profile_models
                .as_ref()
                .is_some_and(|models| models.iter().any(|configured| configured == model))
            && !jcode_base::provider::known_anthropic_model_ids()
                .iter()
                .any(|known| known == model)
        {
            anyhow::bail!("Model {} not supported by Anthropic provider", model);
        }
        self.direct_transport
            .tenant_model_fallback
            .store(false, Ordering::Release);
        *self
            .model
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = model.to_string();
        match self.reasoning_effort.write() {
            Ok(mut guard) => {
                if let Some(current) = guard.clone() {
                    *guard = Some(Self::store_effort_for_model(model, &current));
                }
            }
            Err(poisoned) => {
                let mut guard = poisoned.into_inner();
                if let Some(current) = guard.clone() {
                    *guard = Some(Self::store_effort_for_model(model, &current));
                }
            }
        }
        Ok(())
    }

    fn available_models(&self) -> Vec<&'static str> {
        AVAILABLE_MODELS.to_vec()
    }

    fn available_models_for_switching(&self) -> Vec<String> {
        if self.tenant.is_some() {
            return vec![self.model()];
        }
        // Include both routes for model resolution. The picker reads each
        // route's scoped snapshot and never copies these IDs across routes.
        jcode_base::provider::known_anthropic_model_ids()
    }

    fn available_models_display(&self) -> Vec<String> {
        self.available_models_for_switching()
    }

    fn reasoning_effort(&self) -> Option<String> {
        let model = self.model();
        if !Self::model_supports_reasoning_effort(&model) {
            return None;
        }
        // Surface the *effective* effort so the UI/status reflects the Opus
        // default (e.g. `xhigh`) when the user has not picked one explicitly.
        self.effort_for_model(&model)
    }

    fn set_reasoning_effort(&self, effort: &str) -> Result<()> {
        let requested = effort.trim().to_ascii_lowercase();
        if !requested.is_empty()
            && !matches!(
                requested.as_str(),
                "default"
                    | "auto"
                    | "off"
                    | "disabled"
                    | "none"
                    | "low"
                    | "medium"
                    | "high"
                    | "xhigh"
                    | "max"
                    | "swarm"
            )
        {
            anyhow::bail!(
                "Unsupported Anthropic reasoning effort '{}'; expected none|low|medium|high|xhigh|max|swarm",
                effort
            );
        }
        let normalized = Self::normalize_reasoning_effort(effort);
        let model = self.model();
        if normalized.is_some() && !Self::model_supports_reasoning_effort(&model) {
            anyhow::bail!(
                "Reasoning effort is only supported for Claude 3.7 reasoning models and Claude 4.5+ models that expose Anthropic thinking/output_config"
            );
        }
        if normalized.as_deref() == Some("xhigh") && !Self::model_supports_xhigh_effort(&model) {
            anyhow::bail!(
                "Anthropic xhigh effort is not supported by this model (available on Opus 4.7+, Sonnet 5+, and Fable 5+)"
            );
        }
        let normalized = normalized.map(|effort| Self::store_effort_for_model(&model, &effort));
        match self.reasoning_effort.write() {
            Ok(mut guard) => {
                *guard = normalized;
                Ok(())
            }
            Err(poisoned) => {
                *poisoned.into_inner() = normalized;
                Ok(())
            }
        }
    }

    fn available_efforts(&self) -> Vec<&'static str> {
        jcode_provider_core::anthropic_selectable_efforts(&self.model())
    }

    fn service_tier(&self) -> Option<String> {
        match self
            .current_service_tier_for_model(&self.model())
            .as_deref()
        {
            Some("auto") => Some("priority".to_string()),
            _ => None,
        }
    }

    fn set_service_tier(&self, service_tier: &str) -> Result<()> {
        let normalized = Self::normalize_service_tier(service_tier)?;
        if normalized.as_deref() == Some("auto")
            && !Self::model_supports_priority_service_tier(&self.model())
        {
            anyhow::bail!("Anthropic priority fast tier is only supported for Claude Opus 4.8");
        }
        *self
            .service_tier
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = normalized;
        Ok(())
    }

    fn available_service_tiers(&self) -> Vec<&'static str> {
        if Self::model_supports_priority_service_tier(&self.model()) {
            vec!["off", "priority"]
        } else {
            vec![]
        }
    }

    async fn prefetch_models(&self) -> Result<()> {
        self.refresh_catalogs(false).await
    }

    async fn refresh_model_catalog(
        &self,
    ) -> Result<jcode_provider_core::ModelCatalogRefreshSummary> {
        let before_models = self.available_models_display();
        let before_routes = self.model_routes();
        self.refresh_catalogs(true).await?;
        Ok(jcode_provider_core::summarize_model_catalog_refresh(
            before_models,
            self.available_models_display(),
            before_routes,
            self.model_routes(),
        ))
    }

    fn name(&self) -> &'static str {
        "anthropic"
    }

    fn config_profile(&self) -> Option<String> {
        self.profile_name.clone()
    }

    fn gateway_binding(&self) -> Option<String> {
        self.profile_name.as_ref()?;
        jcode_base::provider_catalog::gateway_binding(
            "anthropic-compatible",
            &self.direct_transport.api_url,
        )
    }

    fn context_window(&self) -> usize {
        if self.tenant.is_some() {
            return jcode_provider_core::context_limit_for_model_with_provider(
                &self.model(),
                Some("claude"),
            )
            .unwrap_or(jcode_provider_core::DEFAULT_CONTEXT_LIMIT);
        }
        let oauth = match self.active_resolved_credential() {
            Some(jcode_provider_core::ResolvedCredential::Oauth) => true,
            Some(jcode_provider_core::ResolvedCredential::ApiKey) => false,
            _ => {
                self.credential_mode_snapshot() != AnthropicCredentialMode::ApiKey
                    && self.load_oauth_credentials().is_ok()
            }
        };
        context_window::resolve_for_scope(&self.model(), &self.catalog_scope_for_route(oauth))
    }

    fn supports_image_input(&self) -> bool {
        true
    }

    fn supports_deferred_tools(&self) -> bool {
        // Deferred loading and `tool_reference` are first-party Messages API
        // features. Custom gateways (JCODE_ANTHROPIC_API_URL) may proxy a
        // different backend that rejects the fields, so keep them eager there.
        self.tenant.is_some() || self.direct_transport.api_url == API_URL
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.fork_concrete())
    }

    fn account_pin(&self, kind: AccountProviderKind) -> Option<AccountPin> {
        (kind == AccountProviderKind::Claude)
            .then(|| self.account_pin.get())
            .flatten()
    }

    fn set_account_pin(&self, kind: AccountProviderKind, pin: Option<AccountPin>) -> Result<()> {
        anyhow::ensure!(self.tenant.is_none(), "tenant account is vault-managed");
        if kind != AccountProviderKind::Claude {
            return Ok(());
        }
        if self.account_pin.set(pin) {
            // The cached bearer belongs to the previous account. The next
            // request (or a retry already waiting) re-resolves from the pin.
            if let Ok(mut cached) = self.credentials.try_write() {
                *cached = None;
            }
            auth::credential_signal::bump();
        }
        Ok(())
    }

    fn resolved_account_label(&self, kind: AccountProviderKind) -> Option<String> {
        if kind != AccountProviderKind::Claude {
            return None;
        }
        self.resolved_claude_label()
    }

    async fn invalidate_credentials(&self) {
        self.request_credential.store(0, Ordering::Release);
        let mut cached = self.credentials.write().await;
        *cached = None;
    }

    fn native_result_sender(&self) -> Option<NativeToolResultSender> {
        None // Direct API doesn't use native tool bridge
    }

    /// Split system prompt completion for better cache efficiency
    /// Static content is cached, dynamic content is not
    async fn complete_split(
        &self,
        messages: &[Message],
        tools: &[ToolDefinition],
        system_static: &str,
        system_dynamic: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<EventStream> {
        self.complete_messages(messages, tools, system_static, Some(system_dynamic))
            .await
    }
}

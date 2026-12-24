// Purpose: Implement the shared provider contract for session settings, account selection, model listing and request dispatch.
// Invariants: A changed account invalidates socket state before reload. Browser-only sessions advertise browser models and reject API transports.
// Outbound module/file tree:
// crates/jcode-provider-openai-runtime/src/openai_provider_impl/provider.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/credential_signal.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/chatgpt_web.rs
// ├── crates/jcode-base/src/provider/models.rs
// ├── crates/jcode-base/src/provider/models/model_catalog_state.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-core/src/account_pin.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-core/src/model_id.rs
// ├── crates/jcode-provider-core/src/models.rs
// ├── crates/jcode-provider-openai-runtime/src/account_binding.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/model_capabilities.rs
// ├── crates/jcode-provider-openai-runtime/src/model_options.rs
// ├── crates/jcode-provider-openai-runtime/src/model_selection.rs
// ├── crates/jcode-provider-openai-runtime/src/native_compaction.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_catalog_prefetch.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_prewarm_request.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_provider_impl/completion.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_websocket_prewarm.rs
// ├── crates/jcode-provider-openai-runtime/src/provider_setup.rs
// ├── crates/jcode-provider-openai-runtime/src/request_modes.rs
// ├── crates/jcode-provider-openai-runtime/src/ws_keepalive.rs
// ├── external: anyhow [runtime]
// ├── external: async-trait [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openai-runtime/src/openai_provider_impl/provider.rs
// ├── crates/jcode-provider-openai-runtime/src/account_binding_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/account_binding_tests/catalog_binding.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_credentials_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_provider_impl.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/account_refresh.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/cache_affinity.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/cancelled_replay.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/catalog_tiers.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/models_state.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/opaque_recovery.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/overload_retry.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/persistent_budget_payloads.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/persistent_cancellation.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/persistent_prefix.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/persistent_prefix_fixture.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/reasoning_payloads.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/socket_state.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/terminal_recovery.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/web_catalog_notification.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/web_catalog_review.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/websocket_prewarm.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_websocket_prewarm/tests.rs
// └── crates/jcode-provider-openai-runtime/tests/chatgpt_web_live.rs
use super::*;

#[async_trait]
impl Provider for OpenAIProvider {
    async fn reset_conversation_state(&self) -> Result<()> {
        self.clear_persistent_ws("conversation history replaced")
            .await;
        Ok(())
    }

    /// Saved-account binding (model picker `openai-oauth@label` routes) is the
    /// same per-window pin `/accounts switch` and failover use.
    fn set_session_id(&self, session_id: &str) {
        if session_id.is_empty() {
            return;
        }
        let mut current = self
            .cache_session_id
            .write()
            .unwrap_or_else(|p| p.into_inner());
        if *current != session_id {
            *current = session_id.to_owned();
            drop(current);
            self.prewarm.clear();
            self.clear_persistent_ws_try("OpenAI session changed");
        }
    }

    fn set_oauth_account(&self, label: Option<&str>) -> Result<()> {
        let pin = match label {
            Some(label) => Some(jcode_base::auth::codex::pin_for_label(label)?),
            None => None,
        };
        let selected = pin.is_some();
        self.set_account_pin(AccountProviderKind::OpenAi, pin)?;
        if selected {
            self.browser_only.store(false, AtomicOrdering::Release);
        }
        self.reload_cached_reasoning_efforts();
        Ok(())
    }

    fn oauth_account_label(&self) -> Option<String> {
        self.pinned_account_label()
    }

    fn serving_oauth_account_label(&self) -> Option<String> {
        if let Some(label) = self.oauth_account_label() {
            return Some(label);
        }
        let Ok(credentials) = self.credentials.try_read() else {
            return None;
        };
        if !Self::is_chatgpt_mode(&credentials) || self.is_browser_only() {
            return None;
        }
        let Ok(accounts) = jcode_base::auth::codex::list_accounts() else {
            return None;
        };
        jcode_base::auth::codex::account_label_for_credentials(&accounts, &credentials)
    }

    fn active_oauth_account_email(&self) -> Option<String> {
        self.account_email()
    }

    fn reload_credentials(&self) {
        self.reload_credentials_now();
    }

    fn credential_mode(&self) -> jcode_provider_core::CredentialMode {
        self.credential_mode_snapshot()
    }

    fn set_credential_mode(&self, mode: jcode_provider_core::CredentialMode) -> anyhow::Result<()> {
        OpenAIProvider::set_credential_mode(self, mode)
    }

    fn account_pin(&self, kind: AccountProviderKind) -> Option<AccountPin> {
        (kind == AccountProviderKind::OpenAi)
            .then(|| self.account_pin.get())
            .flatten()
    }

    fn set_account_pin(
        &self,
        kind: AccountProviderKind,
        pin: Option<AccountPin>,
    ) -> anyhow::Result<()> {
        if kind != AccountProviderKind::OpenAi || !self.account_pin.set(pin) {
            return Ok(());
        }
        // A socket (and its previous_response_id chain) opened with the old
        // account's bearer must never carry the next request, and the cached
        // credential belongs to the old account.
        self.clear_persistent_ws_try("session account pin changed");
        self.reload_credentials_now();
        jcode_base::auth::credential_signal::bump();
        Ok(())
    }

    fn resolved_account_label(&self, kind: AccountProviderKind) -> Option<String> {
        self.resolve_account_label(kind)
    }

    async fn prewarm(&self, tools: &[ToolDefinition], system: &str) {
        self.prewarm_request(tools, system).await;
    }

    async fn complete(
        &self,
        messages: &[ChatMessage],
        tools: &[ToolDefinition],
        system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<EventStream> {
        self.start_completion(messages, tools, system).await
    }

    fn name(&self) -> &str {
        "openai"
    }

    fn on_auth_changed(&self) {
        self.reload_credentials_now();
    }

    fn model(&self) -> String {
        self.current_model()
    }

    fn supports_image_input(&self) -> bool {
        !is_chatgpt_web_model(&self.model())
    }

    fn supports_video_input(&self) -> bool {
        !self.is_browser_only() && jcode_base::message::video::astra(&self.model())
    }

    fn supports_deferred_tools(&self) -> bool {
        let model = self.model();
        !is_chatgpt_web_model(&model) && model_supports_additional_tools(&model)
    }

    fn set_model(&self, model: &str) -> Result<()> {
        self.select_model(model)
    }

    fn available_models(&self) -> Vec<&'static str> {
        if self.is_browser_only() {
            // Dynamic IDs belong in available_models_for_switching, not a leaked static list.
            return Vec::new();
        }
        jcode_provider_core::ALL_OPENAI_MODELS.to_vec()
    }

    fn available_models_for_switching(&self) -> Vec<String> {
        let web_models: Vec<String> = jcode_base::provider::chatgpt_web::cached_models()
            .into_iter()
            .map(|model| model.model)
            .collect();
        if self.is_browser_only() {
            return web_models;
        }
        let mut models =
            jcode_base::provider::cached_openai_model_ids_for_scope(&self.catalog_scope())
                .unwrap_or_else(|| vec![self.model()]);
        models.retain(|model| !is_chatgpt_web_model(model));
        for model in web_models.into_iter().rev() {
            models.insert(0, model);
        }
        // Platform-API-only GPT Pro models are absent from the Codex OAuth
        // catalog by design; surface them whenever an OPENAI_API_KEY exists.
        if jcode_base::provider::openai_platform_api_key_configured() {
            for pro in jcode_provider_core::OPENAI_API_ONLY_PRO_MODELS {
                if !models.iter().any(|model| model == pro) {
                    models.push((*pro).to_string());
                }
            }
        }
        models
    }

    fn available_models_display(&self) -> Vec<String> {
        self.available_models_for_switching()
    }

    fn model_capabilities_need_refresh(&self) -> bool {
        if self.is_browser_only()
            || !self
                .credentials
                .try_read()
                .is_ok_and(|creds| Self::is_chatgpt_mode(&creds))
        {
            return false;
        }
        let model = jcode_provider_core::model_id::canonical(&self.model());
        if is_chatgpt_web_model(&model) {
            return false;
        }
        let tiers = self
            .model_service_tiers
            .read()
            .unwrap_or_else(|p| p.into_inner());
        !tiers.contains_key(&model)
            && !tiers.contains_key(jcode_provider_core::model_id::slash_base(&model))
    }

    async fn prefetch_models(&self) -> Result<()> {
        self.prefetch_model_catalog().await
    }

    fn reasoning_effort(&self) -> Option<String> {
        self.effective_reasoning_effort()
    }

    fn set_reasoning_effort(&self, effort: &str) -> Result<()> {
        self.select_reasoning_effort(effort)
    }

    fn available_efforts(&self) -> Vec<&'static str> {
        self.supported_efforts()
    }

    fn service_tier(&self) -> Option<String> {
        self.effective_service_tier(&self.model())
    }

    fn native_compaction_mode(&self) -> Option<String> {
        Some(self.native_compaction_mode.as_str().to_string())
    }

    fn native_compaction_threshold_tokens(&self) -> Option<usize> {
        (self.native_compaction_mode != OpenAINativeCompactionMode::Off)
            .then_some(self.native_compaction_threshold_tokens)
    }

    fn set_service_tier(&self, service_tier: &str) -> Result<()> {
        let normalized = Self::normalize_service_tier(service_tier)?;
        if normalized
            .as_deref()
            .is_some_and(|tier| !self.supports_service_tier(&self.model(), tier))
        {
            anyhow::bail!(
                "Service tier '{}' is not supported for OpenAI model '{}'. Available tiers: {} (or off)",
                service_tier,
                self.model(),
                self.available_service_tiers().join(", ")
            );
        }
        let mut guard = self
            .service_tier
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = normalized;
        Ok(())
    }

    fn available_service_tiers(&self) -> Vec<&'static str> {
        let model = self.model();
        ["priority", "ultrafast", "flex"]
            .into_iter()
            .filter(|tier| self.supports_service_tier(&model, tier))
            .collect()
    }

    fn transport(&self) -> Option<String> {
        if is_chatgpt_web_model(&self.model()) {
            return Some("browser".to_string());
        }
        match self.transport_mode.try_read() {
            Ok(mode) => Some(mode.as_str().to_string()),
            Err(error) => {
                jcode_base::logging::debug(&format!(
                    "OpenAI transport query deferred while settings are in use: {error}"
                ));
                None
            }
        }
    }

    fn set_transport(&self, transport: &str) -> Result<()> {
        if is_chatgpt_web_model(&self.model()) {
            if transport.trim().eq_ignore_ascii_case("browser") {
                return Ok(());
            }
            anyhow::bail!(
                "The '{}' model always uses the browser transport; available transport: browser",
                self.model()
            );
        }
        let mode = match transport.trim().to_ascii_lowercase().as_str() {
            "auto" => OpenAITransportMode::Auto,
            "https" | "http" | "sse" => OpenAITransportMode::HTTPS,
            "websocket" | "ws" | "wss" => OpenAITransportMode::WebSocket,
            other => anyhow::bail!(
                "Unknown transport '{}'. Use: auto, https, or websocket.",
                other
            ),
        };
        match self.transport_mode.try_write() {
            Ok(mut guard) => {
                let clears_persistent_chain = matches!(mode, OpenAITransportMode::HTTPS);
                *guard = mode;
                drop(guard);
                if clears_persistent_chain {
                    self.clear_persistent_ws_try(
                        "switching OpenAI transport to HTTPS invalidated the websocket chain",
                    );
                }
                Ok(())
            }
            Err(_) => Err(anyhow::anyhow!(
                "Cannot change transport while a request is in progress"
            )),
        }
    }

    fn available_transports(&self) -> Vec<&'static str> {
        if is_chatgpt_web_model(&self.model()) {
            return vec!["browser"];
        }
        vec!["auto", "https", "websocket"]
    }

    fn supports_compaction(&self) -> bool {
        true
    }

    fn uses_jcode_compaction(&self) -> bool {
        is_chatgpt_web_model(&self.model())
            || self.native_compaction_mode != OpenAINativeCompactionMode::Auto
    }

    async fn native_compact(
        &self,
        messages: &[ChatMessage],
        existing_summary_text: Option<&str>,
        existing_openai_encrypted_content: Option<&str>,
    ) -> Result<jcode_provider_core::NativeCompactionResult> {
        self.native_compact_request(
            messages,
            existing_summary_text,
            existing_openai_encrypted_content,
        )
        .await
    }

    fn context_window(&self) -> usize {
        self.model_context_window()
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.fork_concrete())
    }

    async fn invalidate_credentials(&self) {
        if let Err(error) = self.sync_credentials().await {
            jcode_base::logging::debug(&format!(
                "Cannot invalidate selected OpenAI login: {error}"
            ));
        }
        self.clear_persistent_ws("credentials invalidated").await;
    }
}

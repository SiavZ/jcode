// Purpose: Construct browser or credential-backed providers and copy settings into independent session forks.
// Invariants: Use the captured API endpoint for key catalogs. Fork the pin and credential cache, retain shared cooldowns and start without a response chain.
// Outbound module/file tree:
// crates/jcode-provider-openai-runtime/src/provider_setup.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/chatgpt_web.rs
// ├── crates/jcode-base/src/provider/models.rs
// ├── crates/jcode-base/src/provider/models/catalog_scope.rs
// ├── crates/jcode-base/src/provider/models/model_catalog_state.rs
// ├── crates/jcode-base/src/provider/openai.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-core/src/account_pin.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-core/src/lib_http_client.rs
// ├── crates/jcode-provider-openai-runtime/src/account_binding.rs
// ├── crates/jcode-provider-openai-runtime/src/chatgpt_web.rs
// ├── crates/jcode-provider-openai-runtime/src/chatgpt_web/turn.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/model_capabilities.rs
// ├── crates/jcode-provider-openai-runtime/src/model_options.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_websocket_prewarm.rs
// ├── crates/jcode-provider-openai-runtime/src/request_modes.rs
// ├── crates/jcode-provider-openai-runtime/src/response_endpoints.rs
// ├── external: chrono [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openai-runtime/src/provider_setup.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_credentials_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_provider_impl/provider.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/account_refresh.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/catalog_tiers.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/models_state.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/web_catalog_review.rs
// └── crates/jcode-provider-openai-runtime/tests/chatgpt_web_live.rs
use super::*;

impl OpenAIProvider {
    fn new_cache_session_id() -> String {
        static NEXT_ID: AtomicU64 = AtomicU64::new(1);
        format!(
            "jcode-{}-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_micros(),
            NEXT_ID.fetch_add(1, AtomicOrdering::Relaxed)
        )
    }

    pub fn new(credentials: CodexCredentials) -> Self {
        Self::new_inner(credentials, false)
    }

    /// Construct the OpenAI runtime for browser-backed models when no Codex or
    /// platform API credential exists. API models remain unavailable until a
    /// later auth refresh successfully loads credentials.
    pub fn new_browser_only() -> Self {
        Self::new_inner(
            CodexCredentials {
                access_token: String::new(),
                refresh_token: String::new(),
                id_token: None,
                account_id: None,
                expires_at: None,
            },
            true,
        )
    }

    fn new_inner(credentials: CodexCredentials, browser_only: bool) -> Self {
        let credential_mode = if browser_only {
            OpenAICredentialMode::Auto
        } else {
            OpenAICredentialMode::from_runtime_env(jcode_provider_core::DualAuthProvider::OpenAI)
        };
        let credentials = if browser_only {
            credentials
        } else {
            match credential_mode {
                OpenAICredentialMode::Auto => credentials,
                OpenAICredentialMode::OAuth | OpenAICredentialMode::ApiKey => {
                    load_credentials_for_mode(credential_mode, &AccountPinSlot::default())
                        .unwrap_or(credentials)
                }
            }
        };

        // Check for model override from environment
        let api_base = Self::resolve_api_base();
        let catalog_scope = if Self::is_chatgpt_mode(&credentials) {
            Self::catalog_scope_for(&credentials)
        } else {
            jcode_base::provider::openai_catalog_scope_for_endpoint(
                false,
                &credentials.access_token,
                &api_base,
            )
        };
        let (mut model, browser_model_unset) = if browser_only {
            let selection = configured_value("JCODE_OPENAI_MODEL")
                .map(|model| model.trim().to_string())
                .filter(|model| is_chatgpt_web_model(model))
                .or_else(|| {
                    jcode_base::provider::chatgpt_web::cached_models()
                        .into_iter()
                        .find(|model| model.available)
                        .map(|model| model.model)
                });
            match selection {
                Some(model) => (model, false),
                None => (CHATGPT_WEB_MODEL.to_string(), true),
            }
        } else {
            (
                jcode_env::var("JCODE_OPENAI_MODEL")
                    .unwrap_or_else(|_| {
                        jcode_base::provider::get_best_available_openai_model_for_scope(
                            &catalog_scope,
                        )
                        .unwrap_or_else(|| DEFAULT_MODEL.to_string())
                    })
                    .trim()
                    .to_string(),
                false,
            )
        };
        if !is_chatgpt_web_model(&model)
            && !jcode_base::provider::known_openai_model_ids_for_scope(&catalog_scope)
                .iter()
                .any(|known| known == &model)
        {
            jcode_base::logging::info(&format!(
                "Warning: '{}' is not supported; falling back to '{}'",
                model, DEFAULT_MODEL
            ));
            model = DEFAULT_MODEL.to_string();
        }

        let prompt_cache_key = configured_value("JCODE_OPENAI_PROMPT_CACHE_KEY")
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty());
        let prompt_cache_retention =
            jcode_base::provider::openai::prompt_cache_retention_from_env();
        if prompt_cache_retention.is_none()
            && let Ok(raw) = jcode_env::var("JCODE_OPENAI_PROMPT_CACHE_RETENTION")
            && !raw.trim().is_empty()
        {
            jcode_base::logging::warn(&format!(
                "Unsupported JCODE_OPENAI_PROMPT_CACHE_RETENTION '{}'; expected 'in_memory' or '24h'",
                raw.trim()
            ));
        }
        let max_output_tokens = Self::load_max_output_tokens();
        let reasoning_effort = jcode_base::config::config()
            .provider
            .openai_reasoning_effort
            .as_deref()
            .and_then(Self::normalize_reasoning_effort);
        let service_tier = Self::load_service_tier(
            jcode_base::config::config()
                .provider
                .openai_service_tier
                .as_deref(),
        );
        let transport_mode = OpenAITransportMode::from_config(
            jcode_base::config::config()
                .provider
                .openai_transport
                .as_deref(),
        );
        let native_compaction_mode = OpenAINativeCompactionMode::from_config(
            &jcode_base::config::config()
                .provider
                .openai_native_compaction_mode,
        );
        let native_compaction_threshold_tokens = jcode_base::config::config()
            .provider
            .openai_native_compaction_threshold_tokens
            .max(1000);
        let model_reasoning_efforts =
            jcode_base::provider::cached_openai_reasoning_efforts_for_scope(&catalog_scope)
                .unwrap_or_default();

        let provider = Self {
            client: jcode_provider_core::shared_http_client(),
            api_base,
            credentials: Arc::new(RwLock::new(credentials)),
            account_pin: AccountPinSlot::default(),
            credential_mode: Arc::new(RwLock::new(credential_mode)),
            model: Arc::new(RwLock::new(model)),
            prompt_cache_key,
            cache_session_id: StdRwLock::new(Self::new_cache_session_id()),
            prompt_cache_retention,
            max_output_tokens,
            reasoning_effort: Arc::new(StdRwLock::new(reasoning_effort)),
            model_reasoning_efforts: Arc::new(StdRwLock::new(model_reasoning_efforts)),
            model_service_tiers: Arc::new(StdRwLock::new(
                jcode_base::provider::cached_openai_service_tiers_for_scope(&catalog_scope)
                    .unwrap_or_default(),
            )),
            service_tier: Arc::new(StdRwLock::new(service_tier)),
            native_compaction_mode,
            native_compaction_threshold_tokens,
            transport_mode: Arc::new(RwLock::new(transport_mode)),
            websocket_cooldowns: Arc::clone(&WEBSOCKET_COOLDOWNS),
            websocket_failure_streaks: Arc::clone(&WEBSOCKET_FAILURE_STREAKS),
            persistent_ws: Arc::new(Mutex::new(None)),
            prewarm: Arc::new(openai_websocket_prewarm::PrewarmSlot::default()),
            chatgpt_web: Arc::new(chatgpt_web::ChatGptWebState::new()),
            browser_only: Arc::new(AtomicBool::new(browser_only)),
            browser_model_unset: AtomicBool::new(browser_model_unset),
        };
        provider.revalidate_reasoning_effort();
        provider.warn_unsupported_service_tier();
        provider
    }

    /// Independent runtime for another session: same settings and pin value,
    /// its own credential cache, pin slot, and websocket.
    pub(crate) fn fork_concrete(&self) -> OpenAIProvider {
        let model = self.current_model();
        let mode = self.credential_mode_snapshot();
        let credentials = match self.credentials.try_read() {
            Ok(credentials) => Some(credentials.clone()),
            Err(error) => {
                jcode_base::logging::debug(&format!(
                    "OpenAI fork loading credentials from account storage: {error}"
                ));
                match super::load_credentials_for_mode(mode, &self.account_pin) {
                    Ok(credentials) => Some(credentials),
                    Err(error) => {
                        jcode_base::logging::warn(&format!(
                            "OpenAI fork cannot load credentials, authentication will be required: {error:#}"
                        ));
                        None
                    }
                }
            }
        }
        .unwrap_or_else(|| CodexCredentials {
            access_token: String::new(),
            refresh_token: String::new(),
            id_token: None,
            account_id: None,
            expires_at: None,
        });
        OpenAIProvider {
            api_base: self.api_base.clone(),
            client: self.client.clone(),
            // Each fork is its own session with its own credential cache and
            // pin. Sharing the slot let one session's account switch or
            // refresh rewrite another session's bearer.
            credentials: Arc::new(RwLock::new(credentials)),
            account_pin: self.account_pin.fork(),
            // Each session keeps its own credential mode (a saved-account
            // route on one window must not flip another window to OAuth).
            credential_mode: Arc::new(RwLock::new(self.credential_mode_snapshot())),
            model: Arc::new(RwLock::new(model)),
            prompt_cache_key: self.prompt_cache_key.clone(),
            cache_session_id: StdRwLock::new(
                self.cache_session_id
                    .read()
                    .unwrap_or_else(|p| p.into_inner())
                    .clone(),
            ),
            prompt_cache_retention: self.prompt_cache_retention.clone(),
            max_output_tokens: self.max_output_tokens,
            // Copy the raw stored effort (not the surfaced effective value) so
            // a fork that later switches models does not inherit another
            // model's default as if the user had chosen it.
            reasoning_effort: Arc::new(StdRwLock::new(
                self.reasoning_effort
                    .read()
                    .map(|guard| guard.clone())
                    .unwrap_or_else(|poisoned| poisoned.into_inner().clone()),
            )),
            model_reasoning_efforts: Arc::new(StdRwLock::new(
                self.model_reasoning_efforts
                    .read()
                    .unwrap_or_else(|p| p.into_inner())
                    .clone(),
            )),
            model_service_tiers: Arc::new(StdRwLock::new(
                self.model_service_tiers
                    .read()
                    .unwrap_or_else(|p| p.into_inner())
                    .clone(),
            )),
            service_tier: Arc::new(StdRwLock::new(
                self.service_tier
                    .read()
                    .unwrap_or_else(|p| p.into_inner())
                    .clone(),
            )),
            native_compaction_mode: self.native_compaction_mode,
            native_compaction_threshold_tokens: self.native_compaction_threshold_tokens,
            transport_mode: Arc::clone(&self.transport_mode),
            websocket_cooldowns: Arc::clone(&self.websocket_cooldowns),
            websocket_failure_streaks: Arc::clone(&self.websocket_failure_streaks),
            persistent_ws: Arc::new(Mutex::new(None)),
            prewarm: Arc::new(openai_websocket_prewarm::PrewarmSlot::default()),
            chatgpt_web: Arc::new(chatgpt_web::ChatGptWebState::new()),
            browser_only: Arc::new(AtomicBool::new(self.is_browser_only())),
            browser_model_unset: AtomicBool::new(
                self.browser_model_unset.load(AtomicOrdering::Acquire),
            ),
        }
    }
}

// Purpose: Bind stored credentials to the session pin and select the request model and context window from its catalog.
// Invariants: Synchronize credentials before reloading capabilities. A credential switch or automatic fallback clears the prior response chain.
// Outbound module/file tree:
// crates/jcode-provider-openai-runtime/src/account_binding.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/chatgpt_web.rs
// ├── crates/jcode-base/src/provider/model_catalog_refresh.rs
// ├── crates/jcode-base/src/provider/models.rs
// ├── crates/jcode-base/src/provider/models/catalog_metadata.rs
// ├── crates/jcode-base/src/provider/models/catalog_scope.rs
// ├── crates/jcode-base/src/provider/models/model_catalog_state.rs
// ├── crates/jcode-provider-core/src/account_pin.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-core/src/models.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/model_capabilities.rs
// ├── crates/jcode-provider-openai-runtime/src/model_options.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_credentials.rs
// ├── crates/jcode-provider-openai-runtime/src/ws_keepalive.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openai-runtime/src/account_binding.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/model_selection.rs
// ├── crates/jcode-provider-openai-runtime/src/native_compaction.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_catalog_prefetch.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_credentials_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_prewarm_request.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_provider_impl/completion.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_provider_impl/provider.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/account_refresh.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/catalog_tiers.rs
// ├── crates/jcode-provider-openai-runtime/src/provider_setup.rs
// └── crates/jcode-provider-openai-runtime/src/response_request.rs
use super::*;

/// Load Codex credentials for the given credential mode and account pin.
///
/// Unpinned behaves exactly as before. A pinned instance uses its pinned
/// jcode account for OAuth, and Auto still falls back to the API key when the
/// pinned OAuth account cannot load (mirroring `codex::load_credentials`).
pub(crate) fn load_credentials_for_mode(
    mode: OpenAICredentialMode,
    account_pin: &AccountPinSlot,
) -> Result<CodexCredentials> {
    if account_pin.get().is_none() {
        let result = match mode {
            OpenAICredentialMode::Auto => jcode_base::auth::codex::load_credentials(),
            OpenAICredentialMode::OAuth => jcode_base::auth::codex::load_oauth_credentials(),
            OpenAICredentialMode::ApiKey => jcode_base::auth::codex::load_api_key_credentials(),
        };
        if !matches!(mode, OpenAICredentialMode::ApiKey) {
            account_pin.set_resolved_label(jcode_base::auth::codex::default_account_label());
        }
        return result;
    }
    match mode {
        OpenAICredentialMode::ApiKey => jcode_base::auth::codex::load_api_key_credentials(),
        OpenAICredentialMode::OAuth => {
            openai_stream_runtime::load_scoped_openai_oauth_credentials(account_pin)
                .map(|(creds, _)| creds)
        }
        OpenAICredentialMode::Auto => {
            openai_stream_runtime::load_scoped_openai_oauth_credentials(account_pin)
                .map(|(creds, _)| creds)
                .or_else(|_| jcode_base::auth::codex::load_api_key_credentials())
        }
    }
}

impl OpenAIProvider {
    pub(crate) async fn sync_credentials(&self) -> Result<()> {
        if self.is_browser_only() && is_chatgpt_web_model(&self.current_model()) {
            return Ok(());
        }
        let mode = self.credential_mode.read().await;
        openai_stream_runtime::sync_selected_credentials(
            *mode,
            &self.credentials,
            &self.account_pin,
        )
        .await?;
        self.reload_cached_reasoning_efforts();
        Ok(())
    }

    pub(crate) fn reload_credentials_now(&self) {
        use openai_stream_runtime::{reload_capabilities, scoped_catalog_scope, sync_locked};
        match (
            self.credential_mode.try_read(),
            self.credentials.try_write(),
        ) {
            (Ok(mode), Ok(mut cached)) => {
                if let Err(error) = sync_locked(*mode, &self.account_pin, &mut cached) {
                    jcode_base::logging::debug(&format!(
                        "Cannot reload selected OpenAI login: {error}"
                    ));
                } else {
                    self.browser_only.store(false, AtomicOrdering::Release);
                }
                drop(cached);
                self.reload_cached_reasoning_efforts();
            }
            _ => {
                if let Ok(handle) = tokio::runtime::Handle::try_current() {
                    let slot = Arc::clone(&self.credentials);
                    let mode = Arc::clone(&self.credential_mode);
                    let pin = self.account_pin.clone();
                    let endpoint = self.api_base.clone();
                    let browser_only = Arc::clone(&self.browser_only);
                    let model = Arc::clone(&self.model);
                    let efforts = Arc::clone(&self.model_reasoning_efforts);
                    let tiers = Arc::clone(&self.model_service_tiers);
                    let selected_effort = Arc::clone(&self.reasoning_effort);
                    handle.spawn(async move {
                        let mode = mode.read().await;
                        let mut cached = slot.write().await;
                        match sync_locked(*mode, &pin, &mut cached) {
                            Ok(()) => {
                                let scope = scoped_catalog_scope(&cached, &pin, &endpoint);
                                drop(cached);
                                reload_capabilities(
                                    &scope,
                                    &model.read().await,
                                    &efforts,
                                    &tiers,
                                    &selected_effort,
                                );
                                browser_only.store(false, AtomicOrdering::Release);
                            }
                            Err(error) => jcode_base::logging::debug(&format!(
                                "Cannot reload selected OpenAI login: {error}"
                            )),
                        }
                    });
                }
            }
        }
        self.clear_persistent_ws_try("credentials reloaded");
    }

    pub(crate) fn set_credential_mode(&self, mode: OpenAICredentialMode) -> Result<()> {
        let mut selected = self.credential_mode.try_write().map_err(|_| {
            anyhow::anyhow!("Cannot change OpenAI credential mode while a request is in progress")
        })?;
        let mut cached = self.credentials.try_write().map_err(|_| {
            anyhow::anyhow!("Cannot change OpenAI credential mode while a request is in progress")
        })?;
        let credentials = load_credentials_for_mode(mode, &self.account_pin)?;
        openai_stream_runtime::adopt_stored(&mut cached, credentials);
        *selected = mode;
        self.browser_only.store(false, AtomicOrdering::Release);
        drop(cached);
        drop(selected);
        self.reload_cached_reasoning_efforts();
        self.clear_persistent_ws_try("OpenAI credential mode changed");
        if let Some(route) = mode.auth_route(jcode_provider_core::DualAuthProvider::OpenAI) {
            jcode_base::env::set_var("JCODE_RUNTIME_PROVIDER", route.runtime_provider_key());
        }
        jcode_base::auth::AuthStatus::invalidate_cached_status();
        Ok(())
    }

    pub(super) fn reload_cached_reasoning_efforts(&self) {
        openai_stream_runtime::reload_capabilities(
            &self.catalog_scope(),
            &self.current_model(),
            &self.model_reasoning_efforts,
            &self.model_service_tiers,
            &self.reasoning_effort,
        );
        self.warn_unsupported_service_tier();
        self.revalidate_reasoning_effort();
    }

    pub(crate) fn credential_mode_snapshot(&self) -> OpenAICredentialMode {
        self.credential_mode
            .try_read()
            .map(|mode| *mode)
            .unwrap_or(OpenAICredentialMode::Auto)
    }

    /// Access token the next request from this session would send.
    #[cfg(test)]
    pub(super) async fn resolve_access_token(&self) -> Result<String> {
        self.sync_credentials().await?;
        openai_access_token(&self.credentials, &self.account_pin).await
    }

    pub(super) fn selected_catalog_scope_for(&self, credentials: &CodexCredentials) -> String {
        openai_stream_runtime::scoped_catalog_scope(credentials, &self.account_pin, &self.api_base)
    }

    pub(crate) fn catalog_scope(&self) -> String {
        match self.credentials.try_read() {
            Ok(credentials) => self.selected_catalog_scope_for(&credentials),
            // Writers hold this lock only briefly (token refresh / mode swap).
            // Fall back to the account scope rather than blocking.
            Err(_) => self.pinned_account_label().unwrap_or_else(|| {
                jcode_base::provider::openai_catalog_scope_for_credential(true, "")
            }),
        }
    }

    async fn catalog_scope_async(&self) -> String {
        self.selected_catalog_scope_for(&*self.credentials.read().await)
    }

    pub(super) fn catalog_credential_identity(credentials: &CodexCredentials) -> String {
        credentials
            .account_id
            .as_ref()
            .filter(|value| !value.is_empty())
            .or_else(|| {
                (!credentials.refresh_token.is_empty()).then_some(&credentials.refresh_token)
            })
            .unwrap_or(&credentials.access_token)
            .clone()
    }

    pub(super) async fn model_id(&self) -> String {
        let current = self.model.read().await.clone();
        let scope = self.catalog_scope_async().await;
        let availability = jcode_base::provider::model_availability_for_scope(&scope, &current);

        match availability.state {
            jcode_base::provider::AccountModelAvailabilityState::Unavailable => {
                if let Some(detail) = availability.reason {
                    jcode_base::logging::info(&format!(
                        "Model '{}' currently unavailable ({}); selecting fallback",
                        current, detail
                    ));
                }
                if let Some(fallback) =
                    jcode_base::provider::get_best_available_openai_model_for_scope(&scope)
                    && fallback != current
                {
                    jcode_base::logging::info(&format!(
                        "Model '{}' not available for account; falling back to '{}'",
                        current, fallback
                    ));
                    {
                        let mut w = self.model.write().await;
                        *w = fallback.clone();
                    }
                    self.clear_persistent_ws(
                        "automatic OpenAI model fallback changed the response chain",
                    )
                    .await;
                    return fallback;
                }
            }
            jcode_base::provider::AccountModelAvailabilityState::Unknown => {
                if jcode_base::provider::should_refresh_openai_model_catalog_for_scope(&scope)
                    && jcode_base::provider::begin_openai_model_catalog_refresh_for_scope(&scope)
                {
                    let is_chatgpt_mode = {
                        let creds = self.credentials.read().await;
                        Self::is_chatgpt_mode(&creds)
                    };
                    // Go through the expiry-aware helper so a token that is
                    // about to (or already did) expire gets refreshed before
                    // the catalog request instead of guaranteeing a 401. Fall
                    // back to the raw snapshot if refresh fails; the fetch
                    // will then fail and finish the in-flight marker.
                    let token =
                        match openai_access_token(&self.credentials, &self.account_pin).await {
                            Ok(token) => token,
                            Err(_) if self.pinned_account_label().is_some() => String::new(),
                            Err(_) => self.credentials.read().await.access_token.clone(),
                        };
                    jcode_base::provider::refresh_openai_model_catalog_in_background_at_endpoint(
                        token,
                        is_chatgpt_mode,
                        "openai-request-setup",
                        scope.clone(),
                        self.api_base.clone(),
                    );
                }
            }
            jcode_base::provider::AccountModelAvailabilityState::Available => {}
        }

        current.strip_suffix("[1m]").unwrap_or(&current).to_string()
    }

    pub(super) fn resolve_account_label(&self, kind: AccountProviderKind) -> Option<String> {
        if kind != AccountProviderKind::OpenAi {
            return None;
        }
        self.account_pin
            .resolved_label()
            .or_else(|| {
                self.account_pin
                    .get()
                    .and_then(|pin| jcode_base::auth::codex::resolve_pin(&pin))
            })
            .or_else(jcode_base::auth::codex::default_account_label)
    }

    pub(super) fn model_context_window(&self) -> usize {
        let model = self.current_model();
        if is_chatgpt_web_model(&model)
            && let Some(tokens) = jcode_base::provider::chatgpt_web::context_tokens(
                &model,
                self.effective_reasoning_effort().as_deref(),
            )
        {
            return tokens;
        }
        jcode_base::provider::context_limit_for_model_in_scope(
            &model,
            "openai",
            &self.catalog_scope(),
        )
        .unwrap_or(jcode_provider_core::DEFAULT_CONTEXT_LIMIT)
    }

    pub(super) fn account_email(&self) -> Option<String> {
        let credentials = match self.credentials.try_read() {
            Ok(credentials) => credentials,
            Err(error) => {
                jcode_base::logging::debug(&format!(
                    "OpenAI account identity deferred while credentials are in use: {error}"
                ));
                return None;
            }
        };
        if !Self::is_chatgpt_mode(&credentials) || self.is_browser_only() {
            return None;
        }
        let accounts = match jcode_base::auth::codex::list_accounts() {
            Ok(accounts) => Some(accounts),
            Err(error) => {
                jcode_base::logging::warn(&format!(
                    "Cannot read OpenAI OAuth account identities: {error:#}"
                ));
                None
            }
        };
        accounts
            .and_then(|accounts| {
                accounts.into_iter().find_map(|account| {
                    let matches = (!credentials.access_token.is_empty()
                        && account.access_token == credentials.access_token)
                        || (!credentials.refresh_token.is_empty()
                            && account.refresh_token == credentials.refresh_token);
                    matches.then_some(account.email).flatten()
                })
            })
            .or_else(|| {
                credentials
                    .id_token
                    .as_deref()
                    .and_then(jcode_base::auth::codex::extract_email)
            })
    }
}

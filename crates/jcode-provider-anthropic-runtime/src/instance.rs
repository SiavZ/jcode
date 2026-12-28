// Purpose: Build host and tenant provider instances and select a viable Opus substitute for model-specific quota exhaustion.
// Invariants: Reject invalid tenant snapshots before sending requests and retain configured model and effort when eligible.
// Outbound module/file tree:
// crates/jcode-provider-anthropic-runtime/src/instance.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-anthropic-runtime/src/effort.rs
// ├── crates/jcode-provider-anthropic-runtime/src/error_classification.rs
// ├── crates/jcode-provider-anthropic-runtime/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: reqwest [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// └── external: uuid [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-anthropic-runtime/src/instance.rs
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
// ├── crates/jcode-provider-anthropic-runtime/src/catalog.rs
// ├── crates/jcode-provider-anthropic-runtime/src/context_window.rs
// ├── crates/jcode-provider-anthropic-runtime/src/late_tool_result_tests.rs
// ├── crates/jcode-provider-anthropic-runtime/src/lib.rs
// ├── crates/jcode-provider-anthropic-runtime/src/message_cases_1_tests.rs
// ├── crates/jcode-provider-anthropic-runtime/src/messages.rs
// ├── crates/jcode-provider-anthropic-runtime/src/request_repair.rs
// ├── crates/jcode-provider-anthropic-runtime/src/tenant_native_tests.rs
// ├── crates/jcode-provider-anthropic-runtime/src/tenant_tests.rs
// └── crates/jcode-provider-anthropic-runtime/tests/tenant_wire.rs
use super::*;

/// Quality-first default shared with model routing and first-run selection.
const DEFAULT_MODEL: &str = jcode_provider_core::DEFAULT_CLAUDE_MODEL;

impl AnthropicProvider {
    fn is_usage_exhausted() -> bool {
        let usage = jcode_base::usage::get_sync();
        usage.five_hour >= 0.99 && usage.seven_day >= 0.99
    }

    pub(super) fn best_available_opus_model(exclude: &str) -> Option<String> {
        let mut models = jcode_base::provider::cached_anthropic_model_ids()
            .unwrap_or_else(jcode_base::provider::known_anthropic_model_ids);
        models.retain(|model| {
            let key = strip_1m_suffix(model).to_ascii_lowercase();
            key.contains("claude-opus")
                && strip_1m_suffix(model) != strip_1m_suffix(exclude)
                && !anthropic_model_is_retired(model)
        });
        models.sort_by_key(|model| anthropic_model_quality_rank(model));
        models.into_iter().next()
    }

    pub(super) fn fallback_for_model_scoped_usage(
        selected_model: &str,
        usage: &jcode_base::usage::UsageData,
    ) -> Option<String> {
        (selected_model.to_ascii_lowercase().contains("fable")
            && usage.model_scoped_exhausted(selected_model))
        .then(|| Self::best_available_opus_model(selected_model))
        .flatten()
    }

    pub(super) async fn model_after_oauth_quota_check(
        &self,
        token: &str,
        is_oauth: bool,
        selected_model: String,
    ) -> String {
        if self.tenant.is_some()
            || !is_oauth
            || !selected_model.to_ascii_lowercase().contains("fable")
        {
            return selected_model;
        }
        let Ok(usage) = jcode_base::usage::fetch_usage_for_access_token(token).await else {
            return selected_model;
        };
        let Some(fallback) = Self::fallback_for_model_scoped_usage(&selected_model, &usage) else {
            return selected_model;
        };
        jcode_base::logging::warn(&format!(
            "Anthropic OAuth model-scoped weekly quota for '{}' is exhausted; routing to '{}'",
            selected_model, fallback
        ));
        *self
            .model
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = fallback.clone();
        fallback
    }

    /// Build a native Messages transport without consulting local credentials.
    /// OAuth lifecycle is exclusively owned by the caller's auth proxy.
    pub fn new_tenant(
        spec: jcode_base::provider::external::TenantNativeProviderSpec,
    ) -> Result<Self> {
        spec.validate()?;
        let endpoint = spec.endpoint.clone();
        Ok(Self {
            client: Client::new(),
            model: Arc::new(std::sync::RwLock::new(spec.model.clone())),
            reasoning_effort: Arc::new(std::sync::RwLock::new(None)),
            service_tier: Arc::new(std::sync::RwLock::new(None)),
            credentials: Arc::new(RwLock::new(None)),
            credential_mode: Arc::new(RwLock::new(if spec.oauth {
                AnthropicCredentialMode::OAuth
            } else {
                AnthropicCredentialMode::ApiKey
            })),
            account_pin: AccountPinSlot::default(),
            request_credential: Arc::new(AtomicU8::new(0)),
            max_tokens_override: None,
            oauth_session_id: Uuid::new_v4().to_string(),
            oauth_preflight_done: Arc::new(AtomicBool::new(true)),
            direct_transport: DirectTransportConfig {
                api_url: endpoint.clone().unwrap_or_else(|| {
                    if spec.oauth {
                        API_URL_OAUTH.to_owned()
                    } else {
                        API_URL.to_owned()
                    }
                }),
                oauth_api_url: endpoint,
                tenant: true,
                tenant_model_fallback: Arc::new(AtomicBool::new(spec.allow_model_fallback)),
                headers: Ok(HeaderMap::new()),
                auth_mode: "header".to_owned(),
                auth_header: "x-api-key".to_owned(),
            },
            profile_api_key: None,
            profile_login: None,
            profile_models: None,
            profile_name: None,
            tenant: Some(spec),
        })
    }

    pub fn new() -> Self {
        let model = jcode_env::var("JCODE_ANTHROPIC_MODEL").unwrap_or_else(|_| {
            if Self::is_usage_exhausted() {
                "claude-sonnet-4-6".to_string()
            } else {
                DEFAULT_MODEL.to_string()
            }
        });

        // Trigger background usage fetch so extra_usage is known before first API call
        match tokio::runtime::Handle::try_current() {
            Ok(handle) => {
                handle.spawn(async {
                    jcode_base::usage::get().await;
                });
            }
            Err(error) => {
                jcode_base::logging::debug(&format!("Anthropic usage prewarm deferred: {error}"))
            }
        }

        let max_tokens_override = match jcode_env::var("JCODE_ANTHROPIC_MAX_TOKENS") {
            Ok(raw) => match raw.trim().parse::<u32>() {
                Ok(value) => Some(value),
                Err(error) => {
                    jcode_base::logging::debug(&format!(
                        "Ignoring invalid JCODE_ANTHROPIC_MAX_TOKENS: {error}"
                    ));
                    None
                }
            },
            Err(_) => None,
        };
        let reasoning_effort = jcode_base::config::config()
            .provider
            .anthropic_reasoning_effort
            .as_deref()
            .and_then(Self::normalize_reasoning_effort)
            .map(|effort| Self::store_effort_for_model(&model, &effort));

        let direct_transport = DirectTransportConfig::from_env();
        let profile_api_key = jcode_env::var_os("JCODE_ANTHROPIC_API_BASE")
            .map(|_| load_anthropic_api_key().map_err(|err| format!("{err:#}")));
        let profile_models = active_anthropic_profile_models();
        // The name stays in the environment after the endpoint of the profile was
        // cleared from it. A runtime built then is not one of that profile.
        let profile_name = match jcode_env::var("JCODE_NAMED_PROVIDER_PROFILE") {
            Ok(name) if profile_api_key.is_some() && profile_models.is_some() => Some(name),
            _ => None,
        };
        let profile_login = match (&profile_name, jcode_env::var("JCODE_ANTHROPIC_API_BASE")) {
            (Some(name), Ok(api_base)) => jcode_base::config::config()
                .providers
                .get(name)
                .and_then(|profile| {
                    jcode_base::provider_catalog::ProfileLogin::new(name, profile, &api_base)
                }),
            _ => None,
        };

        Self {
            tenant: None,
            client: jcode_provider_core::shared_http_client(),
            model: Arc::new(std::sync::RwLock::new(model)),
            reasoning_effort: Arc::new(std::sync::RwLock::new(reasoning_effort)),
            service_tier: Arc::new(std::sync::RwLock::new(None)),
            credentials: Arc::new(RwLock::new(None)),
            account_pin: AccountPinSlot::default(),
            credential_mode: Arc::new(RwLock::new(AnthropicCredentialMode::from_runtime_env(
                jcode_provider_core::DualAuthProvider::Anthropic,
            ))),
            request_credential: Arc::new(AtomicU8::new(0)),
            max_tokens_override,
            oauth_session_id: Uuid::new_v4().to_string(),
            oauth_preflight_done: Arc::new(AtomicBool::new(false)),
            direct_transport,
            profile_api_key,
            profile_login,
            profile_models,
            profile_name,
        }
    }
}

impl Default for AnthropicProvider {
    fn default() -> Self {
        Self::new()
    }
}

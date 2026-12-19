// Purpose: Construct environment-selected, Grok subscription and canonical OpenRouter providers.
// Invariants: Keep canonical credentials separate from shared-slot overrides and initialize session state per instance.
// Outbound module/file tree:
// crates/jcode-provider-openrouter-runtime/src/runtime_construction.rs
// ├── crates/jcode-base/src/auth/azure.rs
// ├── crates/jcode-base/src/auth/grok_build.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-core/src/lib_http_client.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/profile_config.rs
// ├── crates/jcode-provider-openrouter-runtime/src/reasoning.rs
// ├── crates/jcode-provider-openrouter-runtime/src/request_headers.rs
// ├── crates/jcode-provider-openrouter-runtime/src/request_options.rs
// ├── crates/jcode-provider-openrouter-runtime/src/runtime_flags.rs
// ├── crates/jcode-provider-openrouter/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openrouter-runtime/src/runtime_construction.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_catalog_merge_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_input_modalities_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/azure_wire.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/context_limits.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/profile_detection.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/profile_options.rs
// └── crates/jcode-provider-openrouter-runtime/src/openrouter_wire_tests.rs
use super::*;

impl OpenRouterProvider {
    pub fn new() -> Result<Self> {
        let new_start = std::time::Instant::now();
        let autodetected_profile = autodetected_openai_compatible_profile();
        let autodetect_ms = new_start.elapsed().as_millis();
        let api_base = configured_api_base();
        let supports_provider_features = provider_features_enabled(&api_base);
        let supports_model_catalog = model_catalog_enabled();
        let send_openrouter_headers = supports_provider_features;
        let auth: AuthResolver = Arc::new(Self::resolve_auth);
        let auth_start = std::time::Instant::now();
        auth()?;
        jcode_base::logging::info(&format!(
            "[TIMING] openrouter_new: autodetect={}ms, auth={}ms, before_auth={}ms",
            autodetect_ms,
            auth_start.elapsed().as_millis(),
            auth_start.duration_since(new_start).as_millis()
        ));
        let profile_id = trimmed_env("JCODE_OPENROUTER_CACHE_NAMESPACE")
            .map(|v| v.to_ascii_lowercase())
            .filter(|id| id == "azure-openai" || openai_compatible_profile_by_id(id).is_some())
            .or_else(|| {
                autodetected_profile
                    .as_ref()
                    .map(|profile| profile.id.clone())
            })
            .or_else(|| {
                openai_compatible_profile_id_for_api_base(&api_base).map(ToString::to_string)
            });
        let builtin_azure = profile_id.as_deref() == Some("azure-openai")
            && configured_api_key_name() == jcode_base::auth::azure::API_KEY_ENV
            && configured_env_file_name() == jcode_base::auth::azure::ENV_FILE;
        let static_context_limits = profile_id
            .as_deref()
            .and_then(openai_compatible_profile_by_id)
            .map_or_else(
                HashMap::new,
                openai_compatible_profile_static_context_limits,
            );
        let static_models = jcode_env::var("JCODE_OPENROUTER_STATIC_MODELS")
            .map(|raw| {
                raw.lines()
                    .map(str::trim)
                    .filter(|line| !line.is_empty())
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_else(|_| {
                autodetected_profile
                    .as_ref()
                    .and_then(|profile| openai_compatible_profile_by_id(&profile.id))
                    .map_or_else(Vec::new, openai_compatible_profile_static_models)
            });

        if jcode_env::var_os("JCODE_OPENROUTER_CACHE_NAMESPACE").is_none()
            && let Some(profile) = autodetected_profile.as_ref()
        {
            jcode_base::env::set_var("JCODE_OPENROUTER_CACHE_NAMESPACE", &profile.id);
        }

        let model = trimmed_env("JCODE_OPENROUTER_MODEL")
            .or_else(|| {
                autodetected_profile
                    .as_ref()
                    .and_then(|profile| profile.default_model.clone())
            })
            .or_else(|| {
                // A built-in profile applied through env (e.g. `--provider auto`
                // enabling a configured DeepSeek key) sets the API base, which
                // disables autodetection above. Fall back to that profile's own
                // default model instead of the OpenRouter default, which the
                // direct endpoint does not serve (#1625).
                profile_id
                    .as_deref()
                    .and_then(openai_compatible_profile_by_id)
                    .map(resolve_openai_compatible_profile)
                    .and_then(|profile| profile.default_model)
            })
            .unwrap_or_else(|| DEFAULT_MODEL.to_string());

        // Parse provider routing from environment
        let provider_routing = if supports_provider_features {
            Self::parse_provider_routing()
        } else {
            ProviderRouting::default()
        };
        let max_tokens = Self::configured_max_tokens(profile_id.as_deref());
        let extra_body = Self::with_profile_default_extra_body(
            profile_id.as_deref(),
            Self::resolve_extra_body(None, &configured_env_file_name()),
        );
        jcode_base::logging::info(&format!(
            "[TIMING] openrouter_new: pre_struct={}ms",
            new_start.elapsed().as_millis()
        ));
        let (thinking_prefill_seed, thinking_prefill_name) =
            Self::resolve_thinking_prefill(None, None, &configured_env_file_name());

        Ok(Self {
            client: jcode_provider_core::shared_http_client(),
            model: Arc::new(RwLock::new(model)),
            reasoning_effort: Arc::new(RwLock::new(if builtin_azure {
                jcode_base::auth::azure::load_reasoning_effort()
                    .as_deref()
                    .and_then(Self::normalize_openai_reasoning_effort)
            } else {
                Self::initial_reasoning_effort(None, profile_id.as_deref())
            })),
            api_base,
            auth,
            supports_provider_features,
            supports_model_catalog,
            profile_id,
            builtin_azure,
            reasoning_effort_support: None,
            disable_reasoning_heuristics: false,
            static_reasoning_config: HashMap::new(),
            max_tokens,
            extra_body,
            thinking_prefill_seed,
            thinking_prefill_name,
            thinking_prefill_non_kimi: false,
            static_models,
            static_model_config: HashMap::new(),
            static_context_limits,
            static_image_input_support: HashMap::new(),
            send_openrouter_headers,
            conversation_id: new_conversation_id(),
            cache_session_id: Mutex::new(None),
            models_cache: Arc::new(RwLock::new(ModelsCache::default())),
            model_catalog_refresh: Arc::new(Mutex::new(ModelCatalogRefreshState::default())),
            provider_routing: Arc::new(RwLock::new(provider_routing)),
            provider_pin: Arc::new(Mutex::new(None)),
            endpoints_cache: Arc::new(RwLock::new(HashMap::new())),
            endpoint_refresh: Arc::new(Mutex::new(EndpointRefreshTracker::default())),
        })
    }

    /// Grok Build subscription over the Grok CLI chat proxy
    /// (`https://cli-chat-proxy.grok.com/v1`, OpenAI-compatible).
    ///
    /// Auth is the Grok CLI OIDC session, not `XAI_API_KEY`. The token is read
    /// from `auth.json` for every request so refreshes (by Jcode or the Grok
    /// CLI) are picked up without rebuilding the provider. Jcode owns tools.
    pub fn new_grok_build_subscription(model: &str) -> Self {
        let static_models = GROK_BUILD_MODELS
            .iter()
            .map(|model| model.to_string())
            .collect::<Vec<_>>();
        let static_context_limits = GROK_BUILD_MODELS
            .iter()
            .map(|model| {
                let limit = if model.contains("grok-code-fast") {
                    256_000
                } else {
                    500_000
                };
                (model.to_string(), limit)
            })
            .collect();
        Self {
            client: jcode_provider_core::shared_http_client(),
            model: Arc::new(RwLock::new(model.to_string())),
            reasoning_effort: Arc::new(RwLock::new(None)),
            api_base: jcode_base::auth::grok_build::chat_proxy_base_url(),
            auth: Arc::new(|| {
                Ok(ProviderAuth::GrokCli {
                    label: GROK_BUILD_AUTH_LABEL.to_string(),
                })
            }),
            supports_provider_features: false,
            // The official CLI discovers releases through GET /v1/models.
            // Static models remain only an offline/pre-discovery fallback.
            supports_model_catalog: true,
            profile_id: Some("grok-build".to_string()),
            builtin_azure: false,
            reasoning_effort_support: Some(false),
            disable_reasoning_heuristics: true,
            static_reasoning_config: HashMap::new(),
            max_tokens: Self::configured_max_tokens(None),
            extra_body: None,
            thinking_prefill_seed: None,
            thinking_prefill_name: None,
            thinking_prefill_non_kimi: false,
            static_models,
            static_model_config: HashMap::new(),
            static_context_limits,
            static_image_input_support: HashMap::new(),
            send_openrouter_headers: false,
            conversation_id: new_conversation_id(),
            cache_session_id: Mutex::new(None),
            models_cache: Arc::new(RwLock::new(ModelsCache::default())),
            model_catalog_refresh: Arc::new(Mutex::new(ModelCatalogRefreshState::default())),
            provider_routing: Arc::new(RwLock::new(ProviderRouting::default())),
            provider_pin: Arc::new(Mutex::new(None)),
            endpoints_cache: Arc::new(RwLock::new(HashMap::new())),
            endpoint_refresh: Arc::new(Mutex::new(EndpointRefreshTracker::default())),
        }
    }

    pub fn new_openrouter_api_key_runtime() -> Result<Self> {
        let auth: AuthResolver = Arc::new(|| {
            let api_key = load_api_key_from_env_or_config(DEFAULT_API_KEY_NAME, DEFAULT_ENV_FILE)
                .ok_or_else(|| {
                let path = jcode_base::storage::app_config_dir()
                    .map(|dir| dir.join(DEFAULT_ENV_FILE).display().to_string())
                    .unwrap_or_else(|_| DEFAULT_ENV_FILE.to_string());
                anyhow::anyhow!(
                    "{} not found in environment or {}",
                    DEFAULT_API_KEY_NAME,
                    path
                )
            })?;
            Ok(ProviderAuth::AuthorizationBearer {
                token: api_key,
                label: DEFAULT_API_KEY_NAME.to_string(),
            })
        });
        auth()?;

        Ok(Self {
            client: jcode_provider_core::shared_http_client(),
            model: Arc::new(RwLock::new(DEFAULT_MODEL.to_string())),
            reasoning_effort: Arc::new(RwLock::new(None)),
            api_base: DEFAULT_API_BASE.to_string(),
            auth,
            supports_provider_features: true,
            supports_model_catalog: true,
            profile_id: None,
            builtin_azure: false,
            reasoning_effort_support: None,
            disable_reasoning_heuristics: false,
            static_reasoning_config: HashMap::new(),
            max_tokens: Self::configured_max_tokens(None),
            extra_body: Self::resolve_extra_body(None, DEFAULT_ENV_FILE),
            thinking_prefill_seed: Self::resolve_thinking_prefill(None, None, DEFAULT_ENV_FILE).0,
            thinking_prefill_name: Self::resolve_thinking_prefill(None, None, DEFAULT_ENV_FILE).1,
            thinking_prefill_non_kimi: false,
            static_models: Vec::new(),
            static_model_config: HashMap::new(),
            static_context_limits: HashMap::new(),
            static_image_input_support: HashMap::new(),
            send_openrouter_headers: true,
            conversation_id: new_conversation_id(),
            cache_session_id: Mutex::new(None),
            models_cache: Arc::new(RwLock::new(ModelsCache::default())),
            model_catalog_refresh: Arc::new(Mutex::new(ModelCatalogRefreshState::default())),
            provider_routing: Arc::new(RwLock::new(Self::parse_provider_routing())),
            provider_pin: Arc::new(Mutex::new(None)),
            endpoints_cache: Arc::new(RwLock::new(HashMap::new())),
            endpoint_refresh: Arc::new(Mutex::new(EndpointRefreshTracker::default())),
        })
    }

    /// Parse provider routing configuration from environment variables
    fn parse_provider_routing() -> ProviderRouting {
        jcode_provider_openrouter::parse_provider_routing_from_env()
    }
}

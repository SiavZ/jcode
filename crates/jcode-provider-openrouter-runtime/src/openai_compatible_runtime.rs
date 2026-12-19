// Purpose: Construct built-in and named compatible providers from resolved settings and model metadata.
// Invariants: Recheck credentials through each instance resolver and preserve per-model overrides.
// Outbound module/file tree:
// crates/jcode-provider-openrouter-runtime/src/openai_compatible_runtime.rs
// ├── crates/jcode-base/src/auth/muse.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-provider-core/src/lib_http_client.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/profile_config.rs
// ├── crates/jcode-provider-openrouter-runtime/src/reasoning.rs
// ├── crates/jcode-provider-openrouter-runtime/src/request_headers.rs
// ├── crates/jcode-provider-openrouter-runtime/src/request_options.rs
// ├── crates/jcode-provider-openrouter/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: reqwest [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openrouter-runtime/src/openai_compatible_runtime.rs
// ├── crates/jcode-provider-openrouter-runtime/src/issue_1056_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/muse_native_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/named_chat_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/ollama_context_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_catalog_merge_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_input_modalities_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_pricing_deadlock_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/azure_wire.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/context_limits.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/effort_selection.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/image_input.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/model_switching.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/named_capabilities.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/profile_options.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/reasoning_wire.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests_additional_tests.rs
// └── crates/jcode-provider-openrouter-runtime/src/wire_cases_1_tests.rs
use super::*;

impl OpenRouterProvider {
    pub fn new_openai_compatible_profile_runtime(
        profile: jcode_base::provider_catalog::OpenAiCompatibleProfile,
    ) -> Result<Self> {
        let resolved = resolve_openai_compatible_profile(profile);
        let api_base = normalize_api_base(&resolved.api_base).ok_or_else(|| {
            anyhow::anyhow!(
                "OpenAI-compatible profile '{}' has invalid API base '{}'",
                resolved.id,
                resolved.api_base
            )
        })?;
        if profile.id == "muse-subscription" {
            jcode_base::auth::muse::ensure_enabled()?;
        }
        let resolver_profile = resolved.clone();
        let auth: AuthResolver = Arc::new(move || {
            Ok(
                match load_openai_compatible_profile_api_key(&resolver_profile) {
                    Some(token) => ProviderAuth::AuthorizationBearer {
                        token,
                        label: resolver_profile.api_key_env.clone(),
                    },
                    None if !resolver_profile.requires_api_key => ProviderAuth::None {
                        label: "local endpoint (no auth)".to_string(),
                    },
                    None => {
                        if resolver_profile.id == "muse-subscription" {
                            anyhow::bail!(
                                "Muse subscription login unavailable. Run `jcode login --provider muse-subscription`. No pay-as-you-go key fallback was attempted."
                            );
                        }
                        let path = jcode_base::storage::app_config_dir()
                            .map(|dir| dir.join(&resolver_profile.env_file).display().to_string())
                            .unwrap_or_else(|_| resolver_profile.env_file.clone());
                        anyhow::bail!(
                            "{} credentials not available. {} not found in environment or {}. Run `jcode login --provider {}` first.",
                            resolver_profile.display_name,
                            resolver_profile.api_key_env,
                            path,
                            resolver_profile.id,
                        );
                    }
                },
            )
        });
        auth()?;

        let static_context_limits = openai_compatible_profile_static_context_limits(profile);
        let static_models = openai_compatible_profile_static_models(profile);
        let model = resolved
            .default_model
            .clone()
            .unwrap_or_else(|| DEFAULT_MODEL.to_string());

        Ok(Self {
            client: jcode_provider_core::shared_http_client(),
            model: Arc::new(RwLock::new(model)),
            reasoning_effort: Arc::new(RwLock::new(Self::initial_reasoning_effort(
                None,
                Some(&resolved.id),
            ))),
            api_base,
            auth,
            supports_provider_features: false,
            supports_model_catalog: true,
            profile_id: Some(resolved.id.clone()),
            builtin_azure: false,
            reasoning_effort_support: None,
            disable_reasoning_heuristics: false,
            static_reasoning_config: HashMap::new(),
            max_tokens: Self::configured_max_tokens(Some(&resolved.id)),
            extra_body: Self::resolve_extra_body(None, &resolved.env_file),
            thinking_prefill_seed: Self::resolve_thinking_prefill(None, None, &resolved.env_file).0,
            thinking_prefill_name: Self::resolve_thinking_prefill(None, None, &resolved.env_file).1,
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
        })
    }
}

fn load_named_profile_api_key(
    env_key: &str,
    profile: &jcode_base::config::NamedProviderConfig,
) -> Option<String> {
    if let Some(env_file) = profile
        .env_file
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        return load_api_key_from_env_or_config(env_key, env_file);
    }

    trimmed_env(env_key)
}

impl OpenRouterProvider {
    pub fn new_named_openai_compatible(
        profile_name: &str,
        profile: &jcode_base::config::NamedProviderConfig,
    ) -> Result<Self> {
        // The OpenRouter/OpenAI-compatible catalog cache helpers are currently
        // process-env scoped. Named provider profiles are constructed directly
        // in several CLI/TUI paths, so make sure their cache namespace is active
        // before any model-cache reads/writes happen. Without this, a custom
        // endpoint can accidentally display the default OpenRouter catalog.
        jcode_base::env::set_var("JCODE_OPENROUTER_CACHE_NAMESPACE", profile_name);
        let api_base = normalize_api_base(&profile.base_url).ok_or_else(|| {
            anyhow::anyhow!("Provider profile '{}' has invalid base_url", profile_name)
        })?;
        let auth_profile = profile.clone();
        let auth: AuthResolver = Arc::new(move || {
            let key_env = auth_profile
                .api_key_env
                .as_deref()
                .map(str::trim)
                .filter(|v| !v.is_empty());
            let key_label = key_env.unwrap_or("inline api_key").to_string();
            let key = key_env
                .and_then(|name| load_named_profile_api_key(name, &auth_profile))
                .or_else(|| auth_profile.api_key.clone());
            Ok(match auth_profile.auth {
                jcode_base::config::NamedProviderAuth::None => ProviderAuth::None {
                    label: "local endpoint (no auth)".to_string(),
                },
                jcode_base::config::NamedProviderAuth::Bearer => {
                    ProviderAuth::AuthorizationBearer {
                        token: key.ok_or_else(|| {
                            anyhow::anyhow!("{} not found in environment", key_label)
                        })?,
                        label: key_label,
                    }
                }
                jcode_base::config::NamedProviderAuth::Header => ProviderAuth::HeaderValue {
                    header_name: HeaderName::from_bytes(
                        auth_profile
                            .auth_header
                            .as_deref()
                            .unwrap_or("api-key")
                            .as_bytes(),
                    )?,
                    value: key
                        .ok_or_else(|| anyhow::anyhow!("{} not found in environment", key_label))?,
                    label: key_label,
                },
            })
        });
        auth()?;
        let model = profile
            .default_model
            .clone()
            .unwrap_or_else(|| DEFAULT_MODEL.to_string());
        let static_models = profile
            .models
            .iter()
            .map(|m| m.id.trim())
            .filter(|id| !id.is_empty())
            .map(ToString::to_string)
            .collect::<Vec<_>>();
        let static_context_limits = profile
            .models
            .iter()
            .filter_map(|model| {
                let id = model.id.trim();
                if id.is_empty() {
                    return None;
                }
                model
                    .context_window
                    .map(|limit| (id.to_ascii_lowercase(), limit))
            })
            .collect::<HashMap<_, _>>();
        let static_image_input_support = profile
            .models
            .iter()
            .filter_map(|model| {
                let id = model.id.trim();
                if id.is_empty() || (model.input.is_empty() && model.supports_chat != Some(false)) {
                    return None;
                }
                let supports_images = model
                    .input
                    .iter()
                    .any(|input| input.eq_ignore_ascii_case("image"));
                Some((id.to_ascii_lowercase(), supports_images))
            })
            .collect::<HashMap<_, _>>();
        let static_reasoning_config = profile
            .models
            .iter()
            .filter_map(|model| {
                let id = model.id.trim();
                if id.is_empty()
                    || (model.reasoning.is_none()
                        && model.reasoning_effort.is_none()
                        && model.reasoning_efforts.is_empty())
                {
                    return None;
                }
                Some((
                    id.to_ascii_lowercase(),
                    (
                        model.reasoning,
                        model.reasoning_effort.clone(),
                        model.reasoning_efforts.clone(),
                    ),
                ))
            })
            .collect::<HashMap<_, _>>();
        let (thinking_prefill_seed, thinking_prefill_name) = Self::resolve_thinking_prefill(
            profile.thinking_prefill.as_deref(),
            profile.prefill_name.as_deref(),
            profile
                .env_file
                .as_deref()
                .filter(|name| is_safe_env_file_name(name))
                .unwrap_or(DEFAULT_ENV_FILE),
        );
        let provider = Self {
            client: jcode_provider_core::shared_http_client(),
            model: Arc::new(RwLock::new(model)),
            reasoning_effort: Arc::new(RwLock::new(None)),
            api_base,
            auth,
            supports_provider_features: matches!(
                profile.provider_type,
                jcode_base::config::NamedProviderType::OpenRouter
            ) || profile.provider_routing
                || profile.allow_provider_pinning,
            supports_model_catalog: profile.model_catalog
                || matches!(
                    profile.provider_type,
                    jcode_base::config::NamedProviderType::OpenRouter
                ),
            profile_id: Some(profile_name.to_string()),
            builtin_azure: false,
            reasoning_effort_support: profile.supports_reasoning_effort,
            disable_reasoning_heuristics: profile.disable_reasoning_heuristics,
            static_reasoning_config,
            max_tokens: Self::configured_max_tokens(Some(profile_name)),
            extra_body: Self::resolve_extra_body(
                profile.extra_body.as_ref(),
                profile
                    .env_file
                    .as_deref()
                    .filter(|name| is_safe_env_file_name(name))
                    .unwrap_or(DEFAULT_ENV_FILE),
            ),
            thinking_prefill_seed,
            thinking_prefill_name,
            thinking_prefill_non_kimi: profile.thinking_prefill_non_kimi,
            static_models,
            static_model_config: profile
                .models
                .iter()
                .filter(|model| !model.id.trim().is_empty())
                .map(|model| (model.id.trim().to_ascii_lowercase(), model.clone()))
                .collect(),
            static_context_limits,
            static_image_input_support,
            send_openrouter_headers: false,
            conversation_id: new_conversation_id(),
            cache_session_id: Mutex::new(None),
            models_cache: Arc::new(RwLock::new(ModelsCache::default())),
            model_catalog_refresh: Arc::new(Mutex::new(ModelCatalogRefreshState::default())),
            provider_routing: Arc::new(RwLock::new(ProviderRouting::default())),
            provider_pin: Arc::new(Mutex::new(None)),
            endpoints_cache: Arc::new(RwLock::new(HashMap::new())),
            endpoint_refresh: Arc::new(Mutex::new(EndpointRefreshTracker::default())),
        };
        let initial_effort = if provider.supports_any_reasoning_effort() {
            provider.configured_effort_for_model()
        } else {
            None
        };
        if let Ok(mut effort) = provider.reasoning_effort.try_write() {
            *effort = initial_effort;
        }
        Ok(provider)
    }
}

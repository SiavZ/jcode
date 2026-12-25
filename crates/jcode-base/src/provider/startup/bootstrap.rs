// Purpose: Initialize configured provider slots, apply captured account pins and choose the initial model.
// Invariants: Hydrate cached usage before routing, retain explicit choices and keep compatible runtimes separate from OpenRouter.
// Outbound module/file tree:
// crates/jcode-base/src/provider/startup/bootstrap.rs
// ├── crates/jcode-base/src/auth/antigravity.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/claude_code.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/auth/oauth.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/accessors.rs
// ├── crates/jcode-base/src/provider/anthropic.rs
// ├── crates/jcode-base/src/provider/bedrock.rs
// ├── crates/jcode-base/src/provider/catalog_memo.rs
// ├── crates/jcode-base/src/provider/config_default.rs
// ├── crates/jcode-base/src/provider/external.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/openrouter.rs
// ├── crates/jcode-base/src/provider/provider_defaults.rs
// ├── crates/jcode-base/src/provider/selection.rs
// ├── crates/jcode-base/src/provider/startup.rs
// ├── crates/jcode-base/src/provider/startup/refresh.rs
// ├── crates/jcode-base/src/provider/startup/session_pool.rs
// ├── crates/jcode-base/src/provider/state.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/provider/startup/bootstrap.rs
// ├── crates/jcode-base/src/provider/fork.rs
// ├── crates/jcode-base/src/provider/jcode.rs
// ├── crates/jcode-base/src/provider/startup.rs
// ├── crates/jcode-base/src/provider/startup_account_pins.rs
// ├── crates/jcode-base/src/provider/tests/auth_refresh.rs
// ├── crates/jcode-base/src/provider/tests/external_auth_refresh.rs
// ├── crates/jcode-base/src/provider/tests/model_resolution.rs
// ├── crates/jcode-base/src/provider/tests/profile_refresh.rs
// ├── crates/jcode-base/src/provider/tests/runtime_delegation.rs
// ├── crates/jcode-base/src/provider/tests/startup_pool.rs
// └── crates/jcode-base/src/provider/tests/startup_pool/defaults.rs
use super::*;

impl MultiProvider {
    pub(in crate::provider) fn startup_account_runtime(
        key: &str,
        pin: Option<&AccountPin>,
        kind: AccountProviderKind,
    ) -> Option<Arc<dyn Provider>> {
        let runtime = external::instantiate_expected_external_provider(key)?;
        if let Some(pin) = pin
            && let Err(error) = runtime.set_account_pin(kind, Some(pin.clone()))
        {
            crate::logging::warn(&format!(
                "Could not initialize startup {key} account: {error:#}"
            ));
            return None;
        }
        Some(runtime)
    }

    pub(in crate::provider) fn new_with_auth_status(auth_status: auth::AuthStatus) -> Self {
        Self::new_with_startup_pins(auth_status, &std::collections::BTreeMap::new())
    }

    pub(in crate::provider) fn new_with_startup_pins(
        auth_status: auth::AuthStatus,
        pins: &std::collections::BTreeMap<String, AccountPin>,
    ) -> Self {
        let provider_init_start = std::time::Instant::now();
        // A restarted/reexec'd daemon has no usage RAM yet. Restore dated,
        // account-scoped last-good limits before choosing or binding a route.
        // Render-time quota accessors remain strictly memory-only.
        crate::usage::hydrate_persisted_account_usage();
        crate::provider::account_failover::restore_saved_exhaustion();
        let cfg = crate::config::config();
        let provider_state = ProviderState::from_parts(cfg, &auth_status);
        let initial_provider = Self::initial_provider_from_env();
        let mut default_named_provider_profile: Option<String> = None;
        if initial_provider.is_none()
            && jcode_env::var_os("JCODE_PROVIDER_PROFILE_ACTIVE").is_none()
            && jcode_env::var_os("JCODE_NAMED_PROVIDER_PROFILE").is_none()
            && let Some(pref) = provider_state.default_provider_key()
        {
            if let Some(profile) =
                crate::provider_catalog::resolve_openai_compatible_profile_selection(pref)
            {
                crate::provider_catalog::apply_openai_compatible_profile_env(Some(profile));
            } else if cfg.providers.contains_key(pref) {
                match crate::provider_catalog::apply_named_provider_profile_env_from_config(
                    pref, cfg,
                ) {
                    Ok(profile_name) => {
                        crate::env::set_var("JCODE_PROVIDER_PROFILE_NAME", &profile_name);
                        crate::env::set_var("JCODE_PROVIDER_PROFILE_ACTIVE", "1");
                        default_named_provider_profile = Some(profile_name);
                    }
                    Err(err) => crate::logging::warn(&format!(
                        "Failed to apply default provider profile '{}': {}",
                        pref, err
                    )),
                }
            }
        }

        let creds_start = std::time::Instant::now();
        let has_claude_creds = pins.contains_key("claude")
            || auth::claude::load_credentials().is_ok()
            || anthropic::has_anthropic_api_key();
        let has_openai_creds =
            pins.contains_key("openai") || auth::codex::load_credentials().is_ok();
        let has_copilot_api = provider_state.auth_status().copilot_has_api_token;
        let has_antigravity_creds = auth::antigravity::official_cli_available();
        let has_gemini_creds = provider_state.auth_status().gemini == auth::AuthState::Available;
        let has_cursor_creds = provider_state
            .auth_status()
            .assessment_for_provider(crate::provider_catalog::CURSOR_LOGIN_PROVIDER)
            .is_available();
        // Claude Code mode is available when the configured binary exists. The
        // CLI owns its own login, so jcode cannot (and must not) inspect it.
        let has_claude_code_binary = auth::claude_code::binary_available();
        let has_bedrock_creds = bedrock::BedrockProvider::has_credentials();
        let has_openrouter_creds = openrouter::has_credentials();
        let creds_ms = creds_start.elapsed().as_millis();
        let runtimes_start = std::time::Instant::now();

        if jcode_env::var_os("JCODE_USE_CLAUDE_CLI").is_some() {
            crate::logging::warn(
                "JCODE_USE_CLAUDE_CLI has been removed and is ignored. Claude uses the direct Anthropic transport.",
            );
        }

        let anthropic = if has_claude_creds {
            let provider = Self::startup_account_runtime(
                external::ANTHROPIC_RUNTIME,
                pins.get("claude"),
                AccountProviderKind::Claude,
            );
            let active_profile_is_anthropic = jcode_env::var("JCODE_NAMED_PROVIDER_PROFILE")
                .ok()
                .and_then(|name| cfg.providers.get(&name))
                .is_some_and(|profile| {
                    matches!(
                        profile.provider_type,
                        crate::config::NamedProviderType::AnthropicCompatible
                    )
                });
            if active_profile_is_anthropic {
                crate::provider_catalog::clear_anthropic_profile_env();
            }
            provider
        } else {
            None
        };

        let openai = if has_openai_creds {
            Self::startup_account_runtime(
                external::OPENAI_RUNTIME,
                pins.get("openai"),
                AccountProviderKind::OpenAi,
            )
        } else {
            None
        };

        let copilot_api = if has_copilot_api {
            // The composition-root factory handles construction, tier-detection
            // scheduling (eager vs non-interactive deferral), and init-done
            // signaling; None means credentials were missing or invalid.
            let copilot_init_start = std::time::Instant::now();
            let provider =
                external::instantiate_expected_external_provider(external::COPILOT_RUNTIME);
            match &provider {
                Some(_) => crate::logging::info(&format!(
                    "Copilot API provider initialized (direct API) in {}ms",
                    copilot_init_start.elapsed().as_millis()
                )),
                None => crate::logging::info("Failed to initialize Copilot API (no credentials)"),
            }
            provider
        } else {
            None
        };

        let antigravity_provider = if has_antigravity_creds {
            external::instantiate_expected_external_provider(external::ANTIGRAVITY_RUNTIME)
        } else {
            None
        };

        let gemini_provider = if has_gemini_creds {
            external::instantiate_expected_external_provider(external::GEMINI_RUNTIME)
        } else {
            None
        };

        let cursor_provider = if has_cursor_creds {
            external::instantiate_expected_external_provider(external::CURSOR_RUNTIME)
        } else {
            None
        };

        let claude_code_provider = if has_claude_code_binary {
            Self::startup_account_runtime(
                external::CLAUDE_CODE_RUNTIME,
                pins.get("claude-code"),
                AccountProviderKind::ClaudeCode,
            )
        } else {
            None
        };

        let bedrock_provider = if has_bedrock_creds {
            Some(Arc::new(new_bedrock_provider()))
        } else {
            None
        };

        let active_named_profile_is_anthropic = jcode_env::var("JCODE_NAMED_PROVIDER_PROFILE")
            .ok()
            .or_else(|| default_named_provider_profile.clone())
            .and_then(|name| cfg.providers.get(&name))
            .is_some_and(|profile| {
                matches!(
                    profile.provider_type,
                    crate::config::NamedProviderType::AnthropicCompatible
                )
            });
        let openrouter = if has_openrouter_creds && !active_named_profile_is_anthropic {
            let named_profile = jcode_env::var("JCODE_NAMED_PROVIDER_PROFILE")
                .ok()
                .or_else(|| default_named_provider_profile.clone());
            let spec = named_profile
                .as_deref()
                .and_then(|profile_name| {
                    cfg.providers.get(profile_name).map(|profile| {
                        external::OpenRouterRuntimeSpec::NamedProfile {
                            name: profile_name.to_string(),
                            config: Box::new(profile.clone()),
                        }
                    })
                })
                .unwrap_or(external::OpenRouterRuntimeSpec::Default);
            match external::instantiate_openrouter_runtime(spec) {
                Ok(p) => Some(p),
                Err(e) => {
                    crate::logging::info(&format!("Failed to initialize OpenRouter: {}", e));
                    None
                }
            }
        } else {
            None
        };

        let copilot_premium_zero = matches!(
            jcode_env::var("JCODE_COPILOT_PREMIUM").ok().as_deref(),
            Some("0")
        );
        let availability = ProviderAvailability {
            openai: openai.is_some(),
            claude: anthropic.is_some(),
            copilot: copilot_api.is_some(),
            antigravity: antigravity_provider.is_some(),
            gemini: gemini_provider.is_some(),
            cursor: cursor_provider.is_some(),
            bedrock: bedrock_provider.is_some(),
            openrouter: openrouter.is_some(),
            claude_code: claude_code_provider.is_some(),
            copilot_premium_zero,
        };
        let mut active = Self::auto_default_provider(availability);

        if copilot_premium_zero && matches!(active, ActiveProvider::Copilot) {
            crate::logging::info(
                "Copilot premium mode is Zero (free requests) - defaulting to Copilot provider",
            );
        }

        if let Some(initial) = initial_provider {
            active = initial;
            let is_configured = availability.is_configured(initial);
            if is_configured {
                let display = if matches!(initial, ActiveProvider::OpenRouter) {
                    crate::provider_catalog::active_openai_compatible_display_name()
                        .unwrap_or_else(|| Self::provider_key(initial).to_string())
                } else {
                    Self::provider_key(initial).to_string()
                };
                crate::logging::info(&format!(
                    "Using initial provider '{}' from CLI/environment",
                    display
                ));
            } else {
                crate::logging::warn(&format!(
                    "Initial provider '{}' is not configured; requests will fail until credentials are available or another model is selected",
                    Self::provider_key(initial)
                ));
            }
        } else if let Some(pref) = provider_state.default_provider_key() {
            if let Some(selection) = provider_state.default_provider_selection() {
                let preferred = selection.active_provider();
                let is_configured = provider_state
                    .preferred_provider_is_configured(availability)
                    .unwrap_or(false);
                if is_configured {
                    active = preferred;
                    crate::logging::info(&format!(
                        "Using preferred provider '{}' from config via {}",
                        pref,
                        provider_state
                            .preferred_provider_display_label()
                            .unwrap_or_else(|| selection.display_label())
                    ));
                } else {
                    crate::logging::warn(&format!(
                        "Preferred provider '{}' is not configured, using auto-detected default",
                        pref
                    ));
                }
            } else {
                crate::logging::warn(&format!(
                    "Unknown default_provider '{}' in config (expected: claude|claude-code|openai|copilot|antigravity|gemini|cursor|bedrock|openrouter or an OpenAI-compatible profile such as deepseek|comtegra|zai|openai-compatible)",
                    pref
                ));
            }
        }

        let result = Self {
            anthropic: RwLock::new(anthropic),
            openai: RwLock::new(openai),
            copilot_api: RwLock::new(copilot_api),
            antigravity: RwLock::new(antigravity_provider),
            gemini: RwLock::new(gemini_provider),
            cursor: RwLock::new(cursor_provider),
            claude_code: RwLock::new(claude_code_provider),
            bedrock: RwLock::new(bedrock_provider),
            openrouter: RwLock::new(openrouter),
            openai_compatible_profiles: RwLock::new(HashMap::new()),
            active_openai_compatible_profile: RwLock::new(None),
            session_id: RwLock::new(None),
            active: RwLock::new(active),
            startup_notices: RwLock::new(Vec::new()),
            initial_provider,
            catalog_scope: next_catalog_scope(),
            routes_memo: Mutex::new(None),
            post_auth_refreshes_pending: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            account_failover: Default::default(),
        };

        // An explicit CLI/environment provider selection owns startup routing.
        // Applying the configured default model here can reactivate its configured
        // provider/profile before the caller pins a dual-auth credential mode.
        let mut preserve_config_default = false;
        if result.initial_provider.is_none()
            && let Some(model) = provider_state.default_model()
        {
            if let Err(e) =
                result.set_config_default_model(model, provider_state.default_provider_key())
            {
                crate::logging::warn(&format!(
                    "Failed to apply default_model '{}' from config: {}",
                    model, e
                ));
            } else {
                preserve_config_default = !result.config_default_allows_pool_selection(
                    model,
                    provider_state.default_provider_key(),
                );
                crate::logging::info(&format!("Applied default model '{}' from config", model));
            }
        }

        for (family, pin) in pins {
            if let Some(kind) = AccountProviderKind::from_key(family)
                && result.account_pin(kind).as_ref() != Some(pin)
                && let Err(error) = result.set_account_pin(kind, Some(pin.clone()))
            {
                crate::logging::warn(&format!(
                    "Could not bind startup {family} account: {error:#}"
                ));
            }
        }
        result.spawn_anthropic_catalog_refresh_if_needed();
        crate::auth::oauth::prefetch_missing_claude_subscription_metadata();
        let runtimes_ms = runtimes_start.elapsed().as_millis();
        let route_start = std::time::Instant::now();
        result.spawn_openai_catalog_refresh_if_needed();
        if !preserve_config_default && pins.is_empty() {
            result.select_fresh_session_pool_route();
        }
        let route_ms = route_start.elapsed().as_millis();
        crate::logging::info(&format!(
            "[TIMING] provider_init parts: creds={creds_ms}ms, runtimes={runtimes_ms}ms, route={route_ms}ms"
        ));
        crate::logging::info(&format!(
            "[TIMING] provider_init: anthropic={}, openai={}, copilot={}, antigravity={}, gemini={}, cursor={}, bedrock={}, openrouter={}, total={}ms",
            result
                .anthropic
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .is_some(),
            result
                .openai
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .is_some(),
            result
                .copilot_api
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .is_some(),
            result
                .antigravity
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .is_some(),
            result
                .gemini
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .is_some(),
            result
                .cursor
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .is_some(),
            result
                .bedrock
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .is_some(),
            result
                .openrouter
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .is_some(),
            provider_init_start.elapsed().as_millis()
        ));
        result
    }

    /// Create a new MultiProvider, detecting available credentials
    pub fn new() -> Self {
        Self::new_with_auth_status(auth::AuthStatus::check())
    }

    /// Create a startup-optimized MultiProvider that avoids expensive auth probes.
    pub fn new_fast() -> Self {
        Self::new_with_auth_status(auth::AuthStatus::check_fast())
    }

    pub fn from_auth_status(auth_status: auth::AuthStatus) -> Self {
        Self::new_with_auth_status(auth_status)
    }
}

impl Default for MultiProvider {
    fn default() -> Self {
        Self::new()
    }
}

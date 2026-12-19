// Purpose: Classify billing transport and expose instance-specific display and route labels.
// Invariants: Subscription identity requires its own endpoint and key label even when the shared transport changes.
// Outbound module/file tree:
// crates/jcode-provider-openrouter-runtime/src/runtime_identity.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-base/src/subscription_catalog.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/profile_config.rs
// └── crates/jcode-provider-openrouter-runtime/src/runtime_flags.rs
// Inbound consuming file tree:
// crates/jcode-provider-openrouter-runtime/src/runtime_identity.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_provider_impl.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/azure_wire.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/model_switching.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/profile_detection.rs
// └── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/profile_options.rs
use super::*;

impl OpenRouterTransportState {
    pub fn from_current_env(runtime_provider: Option<&str>) -> Self {
        if let Some(state) = Self::from_env_marker() {
            return state;
        }

        let runtime_provider = runtime_provider
            .map(|value| value.trim().to_ascii_lowercase())
            .filter(|value| !value.is_empty());

        if matches!(runtime_provider.as_deref(), Some("jcode")) {
            return Self::JcodeSubscription;
        }

        if matches!(runtime_provider.as_deref(), Some("openrouter")) {
            return Self::OpenRouterApiKey;
        }

        if configured_allow_no_auth() {
            return Self::DirectNoAuth;
        }

        if Self::runtime_provider_is_direct_compatible(runtime_provider.as_deref())
            || jcode_env::var_os("JCODE_NAMED_PROVIDER_PROFILE").is_some()
        {
            return Self::DirectApiKey;
        }

        let api_base = configured_api_base();
        if provider_features_enabled(&api_base) {
            Self::OpenRouterApiKey
        } else {
            Self::DirectApiKey
        }
    }

    fn from_env_marker() -> Option<Self> {
        let value = trimmed_env(OPENROUTER_TRANSPORT_STATE_ENV)?.to_ascii_lowercase();

        match value.as_str() {
            "openrouter" | "openrouter-api-key" | "openrouter_byok" | "openrouter-byok" => {
                Some(Self::OpenRouterApiKey)
            }
            "jcode" | "jcode-subscription" | "subscription" => Some(Self::JcodeSubscription),
            "direct" | "direct-api-key" | "openai-compatible" | "compatible-api-key" => {
                Some(Self::DirectApiKey)
            }
            "direct-no-auth" | "no-auth" | "local" => Some(Self::DirectNoAuth),
            other => {
                jcode_base::logging::warn(&format!(
                    "Ignoring invalid {} '{}'; expected openrouter-api-key, jcode-subscription, direct-api-key, or direct-no-auth",
                    OPENROUTER_TRANSPORT_STATE_ENV, other
                ));
                None
            }
        }
    }

    fn runtime_provider_is_direct_compatible(runtime_provider: Option<&str>) -> bool {
        matches!(runtime_provider, Some("openai-compatible" | "azure-openai"))
            || runtime_provider
                .and_then(jcode_base::provider_catalog::openai_compatible_profile_by_id)
                .is_some()
    }

    pub fn accrues_user_api_key_cost(self) -> bool {
        matches!(self, Self::OpenRouterApiKey | Self::DirectApiKey)
    }

    pub fn is_real_openrouter(self) -> bool {
        matches!(self, Self::OpenRouterApiKey)
    }
}

impl OpenRouterProvider {
    pub fn supports_provider_routing_features(&self) -> bool {
        self.supports_provider_features
    }

    /// Human-facing label for the runtime backing this provider instance.
    ///
    /// Unlike the env-var based [`jcode_base::provider_catalog::runtime_provider_display_name`],
    /// this reads the instance's own `profile_id`/`api_base`, so it stays correct
    /// after a runtime `/model` switch to a different OpenAI-compatible profile
    /// (e.g. NVIDIA NIM) even though `name()` is fixed at `"openrouter"`.
    pub fn runtime_display_name(&self) -> String {
        if self.is_jcode_subscription_runtime() {
            return jcode_base::subscription_catalog::JCODE_PROVIDER_DISPLAY_NAME.to_string();
        }

        // Direct OpenAI-compatible profile (NVIDIA NIM, DeepSeek, Z.AI, ...).
        if let Some(profile_id) = self.profile_id.as_deref() {
            if self.builtin_azure {
                return "Azure OpenAI".to_string();
            }
            if let Some(profile) = openai_compatible_profile_by_id(profile_id) {
                return profile.display_name.to_string();
            }
            return profile_id.to_string();
        }

        // Non-aggregator endpoint without a known profile id: classify by base
        // URL so custom OpenAI-compatible endpoints don't masquerade as the
        // public OpenRouter aggregator.
        if !self.supports_provider_features {
            if let Some(profile_id) =
                jcode_base::provider_catalog::openai_compatible_profile_id_for_api_base(
                    &self.api_base,
                )
                && let Some(profile) = openai_compatible_profile_by_id(profile_id)
            {
                return profile.display_name.to_string();
            }
            if jcode_env::var("JCODE_RUNTIME_PROVIDER")
                .is_ok_and(|value| value.trim().eq_ignore_ascii_case("azure-openai"))
            {
                return "Azure OpenAI".to_string();
            }
            if !self.api_base.contains("openrouter.ai") {
                return "OpenAI-compatible".to_string();
            }
        }

        "OpenRouter".to_string()
    }

    pub fn direct_openai_compatible_route_parts(&self) -> Option<(String, String, String)> {
        if self.supports_provider_features {
            return None;
        }

        if self.is_jcode_subscription_runtime() {
            return Some((
                jcode_base::subscription_catalog::JCODE_PROVIDER_DISPLAY_NAME.to_string(),
                jcode_base::subscription_catalog::JCODE_ROUTE_API_METHOD.to_string(),
                self.api_base.clone(),
            ));
        }
        if self.builtin_azure {
            return Some((
                "Azure OpenAI".to_string(),
                "openrouter".to_string(),
                self.api_base.clone(),
            ));
        }

        let provider_label = self
            .profile_id
            .as_deref()
            .map(|profile_id| {
                openai_compatible_profile_by_id(profile_id)
                    .map(|profile| profile.display_name.to_string())
                    .unwrap_or_else(|| profile_id.to_string())
            })
            .unwrap_or_else(|| "OpenAI-compatible".to_string());
        let api_method = self
            .profile_id
            .as_deref()
            .map(|profile_id| format!("openai-compatible:{}", profile_id))
            .unwrap_or_else(|| "openai-compatible".to_string());

        Some((provider_label, api_method, self.api_base.clone()))
    }

    /// The account/device flow exchanges its one-time browser approval for a
    /// scoped `JCODE_API_KEY`, then routes through the OpenAI-compatible
    /// transport slot. Keep that implementation detail out of model-picker
    /// labels: the captured auth label is per-instance and remains stable even
    /// if another provider changes the process environment later.
    fn is_jcode_subscription_runtime(&self) -> bool {
        !self.supports_provider_features
            && self.api_base.trim_end_matches('/')
                == jcode_base::subscription_catalog::DEFAULT_JCODE_API_BASE.trim_end_matches('/')
            && (self.auth)()
                .map(|auth| {
                    auth.label()
                        .eq_ignore_ascii_case(jcode_base::subscription_catalog::JCODE_API_KEY_ENV)
                })
                .unwrap_or(false)
    }
}

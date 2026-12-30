// Purpose: Recognize direct and named profiles, bind subscription runtimes and publish active provider changes.
// Invariants: Validate the target model before changing active slots. Invalidate route memoization after activation.
// Outbound module/file tree:
// crates/jcode-base/src/provider/profile_switch.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/provider/accessors.rs
// ├── crates/jcode-base/src/provider/activation.rs
// ├── crates/jcode-base/src/provider/catalog_memo.rs
// ├── crates/jcode-base/src/provider/external.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/models.rs
// ├── crates/jcode-base/src/provider/registry.rs
// ├── crates/jcode-base/src/provider/startup.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-base/src/subscription_catalog.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/provider/profile_switch.rs
// ├── crates/jcode-base/src/provider/account_selection.rs
// ├── crates/jcode-base/src/provider/completion.rs
// ├── crates/jcode-base/src/provider/config_default.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/route_switch.rs
// ├── crates/jcode-base/src/provider/runtime_identity.rs
// ├── crates/jcode-base/src/provider/runtime_switch.rs
// ├── crates/jcode-base/src/provider/startup/session_pool.rs
// └── crates/jcode-base/src/provider/tests/profile_refresh.rs
use super::*;

impl MultiProvider {
    pub(super) fn set_active_provider(&self, provider: ActiveProvider) {
        *self
            .active
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = provider;
        self.invalidate_routes_memo();
    }

    pub(super) fn openai_compatible_model_prefix(
        model: &str,
    ) -> Option<(crate::provider_catalog::OpenAiCompatibleProfile, &str)> {
        let (prefix, rest) = model.split_once(':')?;
        if explicit_model_provider_prefix(model).is_some() {
            return None;
        }
        let rest = rest.trim();
        if rest.is_empty() {
            return None;
        }

        let profile = crate::provider_catalog::openai_compatible_profile_by_id(prefix)?;
        Some((profile, rest))
    }

    /// Return the active direct OpenAI-compatible runtime when its own catalog
    /// serves `model`. Bare model switches must stay on that runtime rather than
    /// rebinding the shared slot to native OpenRouter.
    pub(super) fn active_openai_compatible_profile_serving_model(
        &self,
        model: &str,
    ) -> Option<Arc<dyn Provider>> {
        if self.active_provider() != ActiveProvider::OpenRouter {
            return None;
        }
        let provider = self.active_openrouter_execution_provider()?;
        if provider.supports_provider_routing_features() {
            return None;
        }
        let (_, api_method, _) = provider.direct_openai_compatible_route_parts()?;
        self.fresh_routes_memo_entry()
            .routes
            .iter()
            .any(|route| route.available && route.model == model && route.api_method == api_method)
            .then_some(provider)
    }

    /// Parse a `<name>:<model>` spec whose prefix is a user-defined named
    /// provider profile from config (`[providers.<name>]`). Built-in provider
    /// prefixes and catalog profile ids take precedence and never reach here.
    pub(super) fn named_provider_profile_model_prefix(model: &str) -> Option<(String, String)> {
        let (prefix, rest) = model.split_once(':')?;
        if explicit_model_provider_prefix(model).is_some()
            || model.split_once(':').is_some_and(|(method, _)| {
                jcode_provider_core::oauth_account_label(method).is_some()
            })
            || Self::openai_compatible_model_prefix(model).is_some()
        {
            return None;
        }
        let prefix = prefix.trim();
        let rest = rest.trim();
        if prefix.is_empty() || rest.is_empty() {
            return None;
        }
        crate::config::config()
            .providers
            .contains_key(prefix)
            .then(|| (prefix.to_string(), rest.to_string()))
    }

    /// Bind (or reuse) the runtime for a named config provider profile and
    /// select `model` on it (issue #444).
    pub(super) fn set_model_on_named_provider_profile(
        &self,
        profile_name: &str,
        model: &str,
    ) -> Result<()> {
        let model = model.trim();
        if model.is_empty() {
            anyhow::bail!("Model cannot be empty");
        }
        let config = crate::config::config()
            .providers
            .get(profile_name)
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("Unknown provider profile '{}'", profile_name))?;

        if matches!(
            config.provider_type,
            crate::config::NamedProviderType::AnthropicCompatible
        ) {
            crate::provider_catalog::apply_named_provider_profile_env(profile_name)?;
            let provider =
                external::instantiate_expected_external_provider(external::ANTHROPIC_RUNTIME)
                    .ok_or_else(|| anyhow::anyhow!("Anthropic runtime is not registered"))?;
            crate::provider_catalog::clear_anthropic_profile_env();
            provider.set_model(model)?;
            *self
                .anthropic
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(provider);
            self.clear_active_openai_compatible_profile();
            self.set_active_provider(ActiveProvider::Claude);
            return Ok(());
        }

        let expected_api_method = format!("openai-compatible:{}", profile_name);
        let api_base = crate::provider_catalog::normalize_api_base(&config.base_url);
        let registry = ProviderRegistry::new(self);
        let provider = {
            let existing = registry
                .compatible_profile(profile_name)
                .filter(|provider| {
                    provider.direct_openai_compatible_route_parts().is_some_and(
                        |(_provider, api_method, address)| {
                            api_method == expected_api_method && Some(address) == api_base
                        },
                    )
                });
            if let Some(provider) = existing {
                provider
            } else {
                let provider = external::instantiate_openrouter_runtime(
                    external::OpenRouterRuntimeSpec::NamedProfile {
                        name: profile_name.to_string(),
                        config: Box::new(config),
                    },
                )?;
                registry
                    .install_compatible_profile(profile_name.to_string(), Arc::clone(&provider));
                provider
            }
        };
        // The standalone compatible runtime consumes a selector too.
        // Pass the profile once so a literal prefix in the ID survives.
        provider.set_model(&format!("{profile_name}:{model}"))?;
        registry.set_active_compatible_profile(profile_name.to_string());
        self.set_active_provider(ActiveProvider::OpenRouter);
        Ok(())
    }

    /// Bind the shared OpenAI-compatible slot to the managed jcode endpoint.
    ///
    /// Subscription model ids intentionally overlap with direct Anthropic and
    /// OpenAI ids. A picker selection therefore cannot be reduced to a bare
    /// model name: doing so lets `set_model`'s family heuristic spend the
    /// user's unrelated provider credentials instead of their subscription.
    pub(super) fn set_model_on_jcode_subscription(&self, model: &str) -> Result<()> {
        let model = model.trim();
        if model.is_empty() {
            anyhow::bail!("Model cannot be empty");
        }
        models::ensure_model_allowed_for_subscription(model)?;
        crate::subscription_catalog::apply_runtime_env();
        crate::provider::activation::ProviderActivation::jcode_subscription(model).apply_env()?;

        // Always construct a fresh environment-derived runtime. Reusing the
        // slot is unsafe because it may currently be OpenRouter or another
        // OpenAI-compatible profile with different credentials and endpoint.
        let runtime =
            external::instantiate_openrouter_runtime(external::OpenRouterRuntimeSpec::Default)?;
        runtime.set_model(model)?;
        let identity = runtime.direct_openai_compatible_route_parts();
        if !identity.as_ref().is_some_and(|(_, api_method, _)| {
            ModelRouteApiMethod::parse(api_method) == ModelRouteApiMethod::JcodeSubscription
        }) {
            anyhow::bail!(
                "Refusing to select jcode subscription: managed runtime identity was not established"
            );
        }

        *self
            .openrouter
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(runtime);
        self.clear_active_openai_compatible_profile();
        self.set_active_provider(ActiveProvider::OpenRouter);
        Ok(())
    }

    pub(super) fn set_model_on_openai_compatible_profile(
        &self,
        profile: crate::provider_catalog::OpenAiCompatibleProfile,
        model: &str,
    ) -> Result<()> {
        let model = model.trim();
        if model.is_empty() {
            anyhow::bail!("Model cannot be empty");
        }
        let resolved = crate::provider_catalog::resolve_openai_compatible_profile(profile);
        if !crate::provider_catalog::openai_compatible_profile_is_configured(profile) {
            anyhow::bail!(
                "{} credentials not available. Run `jcode login --provider {}` first.",
                resolved.display_name,
                resolved.id,
            );
        }

        let profile_id = resolved.id.clone();
        let registry = ProviderRegistry::new(self);
        let provider = {
            let existing = registry.compatible_profile(&profile_id).filter(|provider| {
                provider
                    .direct_openai_compatible_route_parts()
                    .and_then(|(_provider, api_method, _detail)| {
                        api_method
                            .strip_prefix("openai-compatible:")
                            .map(|profile| profile.trim().to_string())
                    })
                    .as_deref()
                    == Some(profile_id.as_str())
            });
            if let Some(provider) = existing {
                provider
            } else {
                let provider = external::instantiate_openrouter_runtime(
                    external::OpenRouterRuntimeSpec::CompatibleProfile(profile),
                )?;
                registry.install_compatible_profile(profile_id.clone(), Arc::clone(&provider));
                provider
            }
        };
        provider.set_model(model)?;
        registry.set_active_compatible_profile(profile_id);
        self.set_active_provider(ActiveProvider::OpenRouter);
        Ok(())
    }
}

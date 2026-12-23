// Purpose: Interpret model specifications and structured route selections for the active session.
// Invariants: Resolve explicit accounts, profiles, CLI instances and subscription routes before generic model inference.
// Outbound module/file tree:
// crates/jcode-base/src/provider/route_switch.rs
// ├── crates/jcode-base/src/auth/claude_code.rs
// ├── crates/jcode-base/src/provider/accessors.rs
// ├── crates/jcode-base/src/provider/account_selection.rs
// ├── crates/jcode-base/src/provider/anthropic.rs
// ├── crates/jcode-base/src/provider/catalog_memo.rs
// ├── crates/jcode-base/src/provider/external.rs
// ├── crates/jcode-base/src/provider/failover.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/models.rs
// ├── crates/jcode-base/src/provider/openai.rs
// ├── crates/jcode-base/src/provider/profile_switch.rs
// ├── crates/jcode-base/src/provider/provider_defaults.rs
// ├── crates/jcode-base/src/provider/registry.rs
// ├── crates/jcode-base/src/provider/route_builders.rs
// ├── crates/jcode-base/src/provider/runtime_switch.rs
// ├── crates/jcode-base/src/provider/selection.rs
// ├── crates/jcode-base/src/provider/startup.rs
// ├── crates/jcode-base/src/provider/startup/refresh.rs
// ├── crates/jcode-provider-core/src/lib.rs
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/provider/route_switch.rs
// ├── crates/jcode-base/src/provider/config_default.rs
// ├── crates/jcode-base/src/provider/fork.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/provider_impl.rs
// ├── crates/jcode-base/src/provider/startup/session_pool.rs
// ├── crates/jcode-base/src/provider/tests/account_failover.rs
// ├── crates/jcode-base/src/provider/tests/billing_failover.rs
// ├── crates/jcode-base/src/provider/tests/billing_siblings.rs
// ├── crates/jcode-base/src/provider/tests/catalog_subscription.rs
// ├── crates/jcode-base/src/provider/tests/compatible_identity.rs
// ├── crates/jcode-base/src/provider/tests/credential_defaults.rs
// ├── crates/jcode-base/src/provider/tests/external_auth_refresh.rs
// ├── crates/jcode-base/src/provider/tests/fork_identity.rs
// ├── crates/jcode-base/src/provider/tests/model_resolution.rs
// ├── crates/jcode-base/src/provider/tests/named_defaults.rs
// ├── crates/jcode-base/src/provider/tests/openai_credentials.rs
// ├── crates/jcode-base/src/provider/tests/pool_billing.rs
// ├── crates/jcode-base/src/provider/tests/profile_catalog.rs
// ├── crates/jcode-base/src/provider/tests/route_transitions.rs
// └── crates/jcode-base/src/provider/tests/startup_pool.rs
use super::*;

impl MultiProvider {
    pub(super) fn switch_configured_provider(&self, provider: &str) -> Result<()> {
        let target = Self::parse_provider_hint(provider)
            .ok_or_else(|| anyhow::anyhow!("Unknown provider `{}`", provider))?;
        if !self.provider_is_configured(target) {
            anyhow::bail!(
                "Provider `{}` is not configured in this session",
                Self::provider_key(target)
            );
        }
        self.set_active_provider(target);
        Ok(())
    }

    pub(super) fn switch_model(&self, model: &str) -> Result<()> {
        self.spawn_anthropic_catalog_refresh_if_needed();
        self.spawn_openai_catalog_refresh_if_needed();
        // Model/profile switches change route availability details; rebuild
        // the catalog on next read instead of serving the memoized copy.
        self.invalidate_routes_memo();

        let requested_model = model.trim();
        if requested_model.is_empty() {
            anyhow::bail!("Model cannot be empty");
        }

        // Claude Code routes run through the official CLI runtime. Intercept
        // the prefix before profile/named-provider resolution so it can never
        // land on native Claude or a same-named compatible profile.
        if let Some(target_model) = requested_model.strip_prefix("claude-code:") {
            let target_model = target_model.trim();
            if target_model.is_empty() {
                anyhow::bail!("Claude Code model cannot be empty");
            }
            return self.set_model_on_provider(ActiveProvider::ClaudeCode, target_model);
        }

        if let Some((prefix, target_model)) = requested_model.split_once(':')
            && let Some((method, label)) = prefix.split_once('@')
            && matches!(method, "claude-oauth" | "openai-oauth")
        {
            return self.set_model_on_saved_account(method, label, target_model);
        }
        // Bare model changes keep the selected login. Explicit generic routes
        // opt back into the normal active-account preference.
        if let Some((prefix, _)) = requested_model.split_once(':')
            && let Some(route) =
                jcode_provider_core::AuthRoute::parse_explicit_credential_prefix(prefix)
        {
            let runtime = match route.provider {
                jcode_provider_core::DualAuthProvider::Anthropic => self.anthropic_provider(),
                jcode_provider_core::DualAuthProvider::OpenAI => self.openai_provider(),
            };
            if let Some(runtime) = runtime {
                runtime.set_oauth_account(None)?;
            }
        }

        if let Some(target_model) = requested_model.strip_prefix("grok-build:") {
            let target_model = target_model.trim();
            if target_model.is_empty() {
                anyhow::bail!("Grok Build model cannot be empty");
            }
            let registry = ProviderRegistry::new(self);
            let provider = registry
                .compatible_profile(GROK_BUILD_PROFILE_ID)
                .or_else(|| {
                    external::instantiate_expected_external_provider(external::GROK_BUILD_RUNTIME)
                })
                .ok_or_else(|| anyhow!("Grok Build is not authenticated"))?;
            provider.set_model(target_model)?;
            registry.install_compatible_profile(GROK_BUILD_PROFILE_ID, provider);
            registry.set_active_compatible_profile(GROK_BUILD_PROFILE_ID);
            self.set_active_provider(ActiveProvider::OpenRouter);
            return Ok(());
        }

        // `jcode:<model>` is the explicit spec for the Jcode subscription
        // runtime. Without this it fell through to the active provider and
        // `--model jcode:gpt-5.5` silently stayed on the previous model.
        if let Some(target_model) = jcode_subscription_model_prefix(requested_model) {
            return self.set_model_on_jcode_subscription(target_model);
        }

        if let Some((profile, target_model)) = Self::openai_compatible_model_prefix(requested_model)
        {
            return self.set_model_on_openai_compatible_profile(profile, target_model);
        }

        // User-defined named provider profiles from config (`[providers.<name>]`).
        // The model picker emits `<name>:<model>` specs for their routes
        // (issue #444), so the switch must bind that profile's runtime instead
        // of falling through to global model-name heuristics.
        if let Some((profile_name, target_model)) =
            Self::named_provider_profile_model_prefix(requested_model)
        {
            return self.set_model_on_named_provider_profile(&profile_name, &target_model);
        }

        // Provider-prefixed model names are explicit routing directives. They
        // must never silently fall through to another provider when the target
        // is unavailable.
        if let Some((target, prefix, target_model)) =
            explicit_model_provider_prefix(requested_model)
        {
            // The single canonical parser decides whether this prefix pins a
            // dual-auth credential (and which provider/mode). Bare `claude:` /
            // `openai:` prefixes route without pinning a credential.
            let pinned = jcode_provider_core::AuthRoute::parse_explicit_credential_prefix(prefix);
            let openai_credential_mode = pinned.and_then(|route| {
                matches!(
                    route.provider,
                    jcode_provider_core::DualAuthProvider::OpenAI
                )
                .then(|| match route.mode {
                    jcode_provider_core::AuthMode::ApiKey => openai::OpenAICredentialMode::ApiKey,
                    jcode_provider_core::AuthMode::Oauth => openai::OpenAICredentialMode::OAuth,
                })
            });
            let anthropic_credential_mode = pinned.and_then(|route| {
                matches!(
                    route.provider,
                    jcode_provider_core::DualAuthProvider::Anthropic
                )
                .then(|| match route.mode {
                    jcode_provider_core::AuthMode::ApiKey => {
                        anthropic::AnthropicCredentialMode::ApiKey
                    }
                    jcode_provider_core::AuthMode::Oauth => {
                        anthropic::AnthropicCredentialMode::OAuth
                    }
                })
            });
            if openai_credential_mode.is_some() || anthropic_credential_mode.is_some() {
                return self.set_model_on_provider_with_credential_modes(
                    target,
                    target_model,
                    openai_credential_mode,
                    anthropic_credential_mode,
                );
            }
            return self.set_model_on_provider(target, target_model);
        }

        // A custom OpenAI-compatible endpoint owns opaque, provider-local model
        // IDs. Keep unprefixed names on that active endpoint, even when they
        // resemble a globally known model family. Picker and slash-command
        // route specs carry explicit prefixes, so the branch above can switch
        // to any configured provider at any time.
        if self.active_provider() == ActiveProvider::OpenRouter
            && self
                .active_openrouter_execution_provider()
                .is_some_and(|provider| !provider.supports_provider_routing_features())
        {
            return self.set_model_on_provider(ActiveProvider::OpenRouter, requested_model);
        }

        // Normalize Copilot-style model names (dots -> hyphens) to canonical form.
        // e.g. "claude-opus-4.6" -> "claude-opus-4-6" so Anthropic accepts it.
        let model = if let Some(canonical) = normalize_copilot_model_name(requested_model) {
            canonical
        } else {
            requested_model
        };

        if let Some((base_model, provider_pin)) = model.rsplit_once('@')
            && !provider_pin.trim().is_empty()
            && let Some(openrouter_model) = openrouter_catalog_model_id(base_model)
        {
            return self.set_model_on_provider(
                ActiveProvider::OpenRouter,
                &format!("{}@{}", openrouter_model, provider_pin),
            );
        }

        // Detect which provider an unprefixed model belongs to.
        let target_provider = provider_for_model(model);
        if let Some(target_provider) = target_provider
            && let Some(target) = provider_from_model_key(target_provider)
        {
            self.set_model_on_provider(target, model)
        } else if let Some(profile) = self.openai_compatible_profile_owning_model(model) {
            // Bare ids from an OpenAI-compatible catalog (`celeris-1`,
            // `mimo-v2.5`, ...) match none of the built-in model-name
            // heuristics. Without this, `/model <bare-id>` fell through to
            // whichever provider happened to be active and failed with a
            // misleading "not supported by <active provider>" error.
            self.set_model_on_openai_compatible_profile(profile, model)
        } else {
            // Unknown model - try current provider.
            self.set_model_on_provider(self.active_provider(), model)
        }
    }

    pub(super) fn apply_route_selection(&self, selection: &RouteSelection) -> Result<()> {
        if selection.model.trim().is_empty() {
            anyhow::bail!("Model cannot be empty");
        }

        // The subscription is a distinct endpoint/auth runtime, not a model
        // alias. Handle its structured identity before converting other routes
        // back into their legacy string specs.
        if selection.runtime_key == RuntimeKey::JcodeSubscription {
            return self.set_model_on_jcode_subscription(&selection.model);
        }

        // A Claude Code route names an instance (account) as well as a model:
        // switch the instance for this session first, then the model.
        if let RuntimeKey::ClaudeCode { instance } = &selection.runtime_key {
            let target = instance
                .clone()
                .unwrap_or_else(crate::auth::claude_code::default_instance_id);
            let current = self
                .account_pin(AccountProviderKind::ClaudeCode)
                .map(|pin| pin.label)
                .unwrap_or_else(crate::auth::claude_code::default_instance_id);
            if current != target {
                let pin = crate::auth::claude_code::pin_for_label(&target)?;
                self.set_account_pin(AccountProviderKind::ClaudeCode, Some(pin))?;
            }
        }

        // Routing-prefix policy lives once in RouteSelection::routed_model_spec
        // so this orchestrator and every single-runtime provider agree on the
        // spec string. set_model then dispatches it to the right sub-provider.
        self.set_model(&selection.routed_model_spec())
    }

    pub(super) fn apply_onboarding_route(&self, selection: &RouteSelection) -> Result<()> {
        if selection.runtime_key != RuntimeKey::Copilot {
            return self.apply_route_selection(selection);
        }
        self.reconcile_auth_if_provider_missing(ActiveProvider::Copilot);
        self.copilot_provider()
            .context("GitHub Copilot is not available. Run `/login copilot`.")?
            .set_onboarding_route(selection)?;
        self.set_active_provider(ActiveProvider::Copilot);
        Ok(())
    }

    pub(super) fn runtime_automatic_model_fallback(&self) -> bool {
        self.active_provider() == ActiveProvider::Copilot
            && self
                .copilot_provider()
                .is_some_and(|p| p.automatic_model_fallback())
    }

    pub(super) fn runtime_set_automatic_model_fallback_for(
        &self,
        model: &str,
        method: Option<&str>,
    ) {
        if self.active_provider() == ActiveProvider::Copilot
            && let Some(p) = self.copilot_provider()
        {
            p.set_automatic_model_fallback_for(model, method);
        }
    }
}

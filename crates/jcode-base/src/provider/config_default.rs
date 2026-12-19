// Purpose: Apply a configured model and optional provider preference at session startup.
// Invariants: Explicit model routing takes precedence and credential prefixes preserve billing identity.
// Outbound module/file tree:
// crates/jcode-base/src/provider/config_default.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/provider/anthropic.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/openai.rs
// ├── crates/jcode-base/src/provider/profile_switch.rs
// ├── crates/jcode-base/src/provider/route_switch.rs
// ├── crates/jcode-base/src/provider/runtime_switch.rs
// ├── crates/jcode-base/src/provider/selection.rs
// ├── crates/jcode-base/src/provider/startup.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-provider-core/src/lib.rs
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/provider/config_default.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/startup/bootstrap.rs
// ├── crates/jcode-base/src/provider/tests/compatible_identity.rs
// ├── crates/jcode-base/src/provider/tests/credential_defaults.rs
// └── crates/jcode-base/src/provider/tests/named_defaults.rs
use super::*;

impl MultiProvider {
    pub(super) fn set_config_default_model(
        &self,
        model: &str,
        default_provider: Option<&str>,
    ) -> Result<()> {
        let model = model.trim();
        if model.is_empty() {
            anyhow::bail!("Model cannot be empty");
        }

        // The model picker persists default_model as a full model spec that
        // may carry an explicit provider/credential prefix (e.g.
        // `claude-api:claude-fable-5`). Provider-local `set_model`
        // implementations validate bare model ids, so a prefixed spec must go
        // through the canonical prefix-aware path. Handing the raw spec to a
        // single provider would make it reject the id and silently keep its
        // fallback default model.
        if explicit_model_provider_prefix(model).is_some()
            || model.split_once(':').is_some_and(|(method, _)| {
                jcode_provider_core::oauth_account_label(method).is_some()
            })
            || Self::openai_compatible_model_prefix(model).is_some()
        {
            return self.set_model(model);
        }

        // A configured default_provider is a routing decision, not just a
        // startup hint. Treat default_model as provider-local when the config
        // names a concrete provider/profile so global model-name heuristics
        // cannot undo that decision. This is especially important for
        // OpenAI-compatible gateways whose model IDs often look like built-in
        // OpenAI, Anthropic, or OpenRouter models.
        if let Some(pref) = default_provider.and_then(|pref| {
            let trimmed = pref.trim();
            (!trimmed.is_empty()).then_some(trimmed)
        }) && let Some(selection) =
            Self::resolve_config_provider_selection(pref, crate::config::config())
        {
            // A known OpenAI-compatible catalog profile (deepseek, zai, ...)
            // must be handled profile-locally. Its `active_provider()` maps to
            // the shared OpenRouter slot, but routing through the generic
            // OpenRouter path would trigger the OpenRouter rebind logic, which
            // replaces the profile runtime with a plain OpenRouter API-key
            // runtime and fails when OPENROUTER_API_KEY is not configured --
            // silently dropping the configured default (issue #448).
            if let selection::ConfigProviderSelection::OpenAiCompatibleProfile(profile_id) =
                &selection
                && let Some(profile) =
                    crate::provider_catalog::openai_compatible_profile_by_id(profile_id)
            {
                return self.set_model_on_openai_compatible_profile(profile, model);
            }

            // Same reasoning for user-defined named provider profiles from
            // config: bind the named profile runtime directly instead of the
            // generic OpenRouter slot path.
            if let selection::ConfigProviderSelection::NamedProfile(profile_name, _) = &selection {
                return self.set_model_on_named_provider_profile(profile_name, model);
            }

            // A dual-auth config provider key (`anthropic-api`, `claude-oauth`,
            // `openai-api`, ...) also pins the OAuth-vs-API credential. Carry
            // that through so the active credential -- and every surface that
            // reads it (header auth tag, model picker) -- matches the route the
            // user configured, instead of leaving the provider in Auto mode
            // (which prefers OAuth) and silently mislabeling an API default.
            //
            // Bare provider keys (`claude`, `anthropic`, `openai`) intentionally
            // do NOT pin a credential: they keep Auto mode (so an API-only user
            // with `default_provider = "claude"` still resolves their key
            // instead of failing to load absent OAuth credentials).
            let pinned = jcode_provider_core::AuthRoute::parse_explicit_credential_prefix(pref);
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
            return self.set_model_on_provider_with_credential_modes(
                selection.active_provider(),
                model,
                openai_credential_mode,
                anthropic_credential_mode,
            );
        }

        self.set_model(model)
    }
}

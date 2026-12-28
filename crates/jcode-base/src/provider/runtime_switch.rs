// Purpose: Select a model on the chosen runtime and route eligible native Claude logins through the CLI.
// Invariants: Apply credential mode before model selection and publish the active provider only after successful configuration.
// Outbound module/file tree:
// crates/jcode-base/src/provider/runtime_switch.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/claude_code.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/provider/accessors.rs
// ├── crates/jcode-base/src/provider/anthropic.rs
// ├── crates/jcode-base/src/provider/external.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/models/availability.rs
// ├── crates/jcode-base/src/provider/openai.rs
// ├── crates/jcode-base/src/provider/profile_switch.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/provider/runtime_switch.rs
// ├── crates/jcode-base/src/provider/account_selection.rs
// ├── crates/jcode-base/src/provider/config_default.rs
// ├── crates/jcode-base/src/provider/mod.rs
// └── crates/jcode-base/src/provider/route_switch.rs
use super::*;

impl MultiProvider {
    /// Claude Code instance serving a native Claude selection: the given saved
    /// account, else the native runtime's pinned or active account. `None`
    /// when that account uses jcode's native API or the CLI is unavailable.
    pub(super) fn claude_cli_instance(&self, label: Option<&str>) -> Option<String> {
        self.claude_code_provider()?;
        let label = match label {
            Some(label) => label.to_string(),
            None => self
                .anthropic_provider()?
                .account_pin(AccountProviderKind::Claude)
                .and_then(|pin| crate::auth::claude::resolve_pin(&pin))
                .or_else(crate::auth::claude::active_account_label)?,
        };
        crate::auth::claude_code::instance_for_account(&label)
    }

    /// A native Claude model selection whose account runs through the CLI
    /// (the default for saved accounts); an API-key selection stays native.
    pub(super) fn claude_selection_via_cli(
        &self,
        mode: Option<CredentialMode>,
        model: &str,
    ) -> Option<Result<()>> {
        let mode = mode.or_else(|| self.anthropic_provider().map(|p| p.credential_mode()));
        if mode == Some(CredentialMode::ApiKey) {
            return None;
        }
        let instance = self.claude_cli_instance(None)?;
        Some(self.select_claude_via_cli(&instance, model))
    }

    /// Serve a saved Claude account through the Claude Code CLI.
    pub(super) fn select_claude_via_cli(&self, instance: &str, model: &str) -> Result<()> {
        let pin = crate::auth::claude_code::pin_for_label(instance)?;
        self.reconcile_auth_if_provider_missing(ActiveProvider::ClaudeCode);
        let cli = self
            .claude_code_provider()
            .context("Claude Code is unavailable")?;
        // Both setters validate before writing. A pin change also changes the
        // failover home, so publish it last, after all model checks succeed.
        let previous = cli.model();
        cli.set_model(jcode_provider_core::strip_own_model_prefix(
            model.trim(),
            "claude-code:",
        ))?;
        if let Err(error) = cli.set_account_pin(AccountProviderKind::ClaudeCode, Some(pin)) {
            cli.set_model(&previous)?;
            return Err(error);
        }
        self.set_active_provider(ActiveProvider::ClaudeCode);
        Ok(())
    }

    pub(super) fn set_model_on_provider(
        &self,
        provider: ActiveProvider,
        model: &str,
    ) -> Result<()> {
        self.set_model_on_provider_with_credential_modes(provider, model, None, None)
    }

    pub(super) fn set_model_on_provider_with_credential_modes(
        &self,
        provider: ActiveProvider,
        model: &str,
        openai_credential_mode: Option<openai::OpenAICredentialMode>,
        anthropic_credential_mode: Option<anthropic::AnthropicCredentialMode>,
    ) -> Result<()> {
        let model = model.trim();
        if model.is_empty() {
            anyhow::bail!("Model cannot be empty");
        }

        self.reconcile_auth_if_provider_missing(provider);

        match provider {
            ActiveProvider::Claude => {
                let switching_from_named_anthropic = jcode_env::var("JCODE_NAMED_PROVIDER_PROFILE")
                    .ok()
                    .and_then(|name| crate::config::config().providers.get(&name))
                    .is_some_and(|profile| {
                        matches!(
                            profile.provider_type,
                            crate::config::NamedProviderType::AnthropicCompatible
                        )
                    });
                if switching_from_named_anthropic {
                    crate::env::remove_var("JCODE_NAMED_PROVIDER_PROFILE");
                    crate::env::remove_var("JCODE_PROVIDER_PROFILE_ACTIVE");
                    crate::env::remove_var("JCODE_PROVIDER_PROFILE_NAME");
                    crate::provider_catalog::clear_anthropic_profile_env();
                    crate::env::set_var(
                        "JCODE_RUNTIME_PROVIDER",
                        match anthropic_credential_mode {
                            Some(mode) => match mode {
                                anthropic::AnthropicCredentialMode::ApiKey => "anthropic-api",
                                anthropic::AnthropicCredentialMode::OAuth => "claude-oauth",
                                anthropic::AnthropicCredentialMode::Auto => "claude",
                            },
                            None => "claude",
                        },
                    );
                    let official = external::instantiate_expected_external_provider(
                        external::ANTHROPIC_RUNTIME,
                    )
                    .ok_or_else(|| anyhow::anyhow!("Anthropic runtime is not registered"))?;
                    *self
                        .anthropic
                        .write()
                        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(official);
                }
                crate::provider_catalog::clear_anthropic_profile_env();
                let model = model_name_for_provider(provider, model);
                if let Some(cli) = self.claude_selection_via_cli(anthropic_credential_mode, &model)
                {
                    return cli;
                }
                if let Some(anthropic) = self.anthropic_provider() {
                    if let Some(mode) = anthropic_credential_mode {
                        anthropic.set_credential_mode(mode)?;
                    }
                    anthropic.set_model(&model)?;
                } else {
                    anyhow::bail!(
                        "Claude credentials not available. Run `jcode login --provider claude` first."
                    );
                }
                self.set_active_provider(ActiveProvider::Claude);
                Ok(())
            }
            ActiveProvider::OpenAI => {
                let Some(openai) = self.openai_provider() else {
                    // No OpenAI runtime: still run the same model-name
                    // validation the runtime itself would. A cross-provider
                    // model under a forced/locked OpenAI selection must report
                    // the real problem (wrong model family), not demand a
                    // login that would never make the model valid. Keeps the
                    // error independent of which credentials exist on disk.
                    if !known_openai_model_ids().iter().any(|known| known == model) {
                        anyhow::bail!(
                            "Unsupported OpenAI model '{}'. Use /model to choose from the models available to your account.",
                            model
                        );
                    }
                    anyhow::bail!(
                        "OpenAI credentials not available. Run `jcode login --provider openai` first."
                    );
                };
                if let Some(mode) = openai_credential_mode {
                    openai.set_credential_mode(mode)?;
                }
                openai.set_model(model)?;
                self.set_active_provider(ActiveProvider::OpenAI);
                Ok(())
            }
            ActiveProvider::Copilot => {
                let Some(copilot) = self.copilot_provider() else {
                    anyhow::bail!(
                        "GitHub Copilot credentials not available. Run `jcode login --provider copilot` first."
                    );
                };
                copilot.set_model(model)?;
                self.set_active_provider(ActiveProvider::Copilot);
                Ok(())
            }
            ActiveProvider::Antigravity => {
                let Some(antigravity) = self.antigravity_provider() else {
                    anyhow::bail!(
                        "Antigravity credentials not available. Run `jcode login --provider antigravity` first."
                    );
                };
                antigravity.set_model(model)?;
                self.set_active_provider(ActiveProvider::Antigravity);
                Ok(())
            }
            ActiveProvider::Gemini => {
                let Some(gemini) = self.gemini_provider() else {
                    anyhow::bail!(
                        "Gemini credentials not available. Run `jcode login --provider gemini` first."
                    );
                };
                gemini.set_model(model)?;
                self.set_active_provider(ActiveProvider::Gemini);
                Ok(())
            }
            ActiveProvider::Cursor => {
                let Some(cursor) = self.cursor_provider() else {
                    anyhow::bail!(
                        "Cursor credentials not available. Run `jcode login --provider cursor` first."
                    );
                };
                cursor.set_model(model)?;
                self.set_active_provider(ActiveProvider::Cursor);
                Ok(())
            }
            ActiveProvider::ClaudeCode => {
                let Some(claude_code) = self.claude_code_provider() else {
                    anyhow::bail!(
                        "Claude Code is not available. Install the Claude Code CLI (`claude`) or set [provider.claude_code].binary."
                    );
                };
                let model = jcode_provider_core::strip_own_model_prefix(model, "claude-code:");
                claude_code.set_model(model)?;
                self.set_active_provider(ActiveProvider::ClaudeCode);
                Ok(())
            }
            ActiveProvider::Bedrock => {
                let Some(bedrock) = self.bedrock_provider() else {
                    anyhow::bail!(
                        "AWS Bedrock credentials not available. Configure AWS credentials and region first."
                    );
                };
                bedrock.set_model(model)?;
                self.set_active_provider(ActiveProvider::Bedrock);
                Ok(())
            }
            ActiveProvider::OpenRouter => {
                if let Some(active_profile) =
                    self.active_openai_compatible_profile_serving_model(model)
                {
                    active_profile.set_model(model)?;
                    self.set_active_provider(ActiveProvider::OpenRouter);
                    return Ok(());
                }

                // Decide whether the slot must be rebound to the real
                // OpenRouter API-key runtime. Rebinding repairs a slot left
                // flavored as a *known catalog profile* runtime by startup
                // profile env (e.g. a Cerebras login applied globally, then
                // the slot was built as Cerebras), so an OpenRouter-targeted
                // switch reaches the real aggregator again. But a *custom*
                // OpenAI-compatible endpoint (generic profile or named config
                // profile) owns the slot
                // legitimately: its model IDs are provider-local and must not
                // be re-routed through OpenRouter (or fail outright because no
                // OPENROUTER_API_KEY is configured).
                let needs_rebind = match self.openrouter_provider().as_deref() {
                    None => true,
                    Some(provider) => {
                        provider.direct_openai_compatible_route_parts().is_some_and(
                            |(_, api_method, _)| {
                                ModelRouteApiMethod::parse(&api_method)
                                    == ModelRouteApiMethod::JcodeSubscription
                            },
                        ) || (!provider.supports_provider_routing_features()
                            && provider
                                .direct_openai_compatible_route_parts()
                                .and_then(|(_provider, api_method, _detail)| {
                                    api_method
                                    .strip_prefix("openai-compatible:")
                                    .map(str::trim)
                                    .and_then(
                                        crate::provider_catalog::openai_compatible_profile_by_id,
                                    )
                                })
                                .map(|profile| {
                                    profile.id != crate::provider_catalog::OPENAI_COMPAT_PROFILE.id
                                })
                                .unwrap_or(false))
                    }
                };
                let (openrouter, install_openrouter) = if needs_rebind {
                    let openrouter = external::instantiate_openrouter_runtime(
                        external::OpenRouterRuntimeSpec::OpenRouterApiKey,
                    )?;
                    (openrouter, true)
                } else {
                    let Some(openrouter) = self.openrouter_provider() else {
                        anyhow::bail!(
                            "OpenRouter/OpenAI-compatible credentials not available. Set the configured API key or run `jcode login --provider openrouter` first."
                        );
                    };
                    (openrouter, false)
                };
                openrouter.set_model(model)?;
                if install_openrouter {
                    *self
                        .openrouter
                        .write()
                        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(openrouter);
                }
                self.clear_active_openai_compatible_profile();
                self.set_active_provider(ActiveProvider::OpenRouter);
                Ok(())
            }
        }
    }
}

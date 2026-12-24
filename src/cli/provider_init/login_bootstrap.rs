// Purpose: Run a login and build the provider that the new credentials select.
// Invariants: The login finishes before the provider is created.
// Outbound module/file tree:
// src/cli/provider_init/login_bootstrap.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/provider/activation.rs
// ├── crates/jcode-base/src/provider/external.rs
// ├── crates/jcode-base/src/provider/jcode.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-provider-antigravity-runtime/src/lib.rs
// ├── crates/jcode-provider-cursor-runtime/src/lib.rs
// ├── crates/jcode-provider-gemini-runtime/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// ├── src/cli/login.rs
// └── src/cli/provider_init.rs
use anyhow::Result;
use std::sync::Arc;

use super::{
    clear_initial_model_provider, disable_subscription_runtime_mode, select_initial_model_provider,
};
use crate::cli::login::run_login_provider;
use crate::provider;
use crate::provider::Provider;
use crate::provider_catalog::{
    LoginProviderDescriptor, LoginProviderTarget, apply_openai_compatible_profile_env,
    resolve_openai_compatible_profile,
};

pub async fn login_and_bootstrap_provider(
    provider: LoginProviderDescriptor,
    account_label: Option<&str>,
) -> Result<Arc<dyn provider::Provider>> {
    run_login_provider(
        provider,
        account_label,
        crate::cli::login::LoginOptions::default(),
    )
    .await?;
    eprintln!();

    let runtime: Arc<dyn provider::Provider> = match provider.target {
        LoginProviderTarget::AutoImport => {
            disable_subscription_runtime_mode();
            Arc::new(provider::MultiProvider::new())
        }
        LoginProviderTarget::Jcode => Arc::new(provider::jcode::JcodeProvider::new()),
        LoginProviderTarget::Claude | LoginProviderTarget::ClaudeApiKey => {
            disable_subscription_runtime_mode();
            Arc::new(provider::MultiProvider::new())
        }
        LoginProviderTarget::OpenAi => {
            disable_subscription_runtime_mode();
            Arc::new(provider::MultiProvider::with_preference(true))
        }
        LoginProviderTarget::GrokBuild => {
            disable_subscription_runtime_mode();
            crate::provider::external::instantiate_external_provider(
                crate::provider::external::GROK_BUILD_RUNTIME,
            )
            .ok_or_else(|| anyhow::anyhow!("Grok Build runtime is not registered"))?
        }
        LoginProviderTarget::ClaudeCode => {
            disable_subscription_runtime_mode();
            select_initial_model_provider("claude-code");
            Arc::new(provider::MultiProvider::new_fast())
        }
        LoginProviderTarget::OpenAiApiKey => {
            disable_subscription_runtime_mode();
            select_initial_model_provider("openai");
            Arc::new(provider::MultiProvider::with_preference(true))
        }
        LoginProviderTarget::OpenRouter => {
            disable_subscription_runtime_mode();
            Arc::new(provider::MultiProvider::new())
        }
        LoginProviderTarget::Bedrock => {
            disable_subscription_runtime_mode();
            select_initial_model_provider("bedrock");
            Arc::new(provider::MultiProvider::new())
        }
        LoginProviderTarget::Azure => {
            disable_subscription_runtime_mode();
            let model = crate::provider::activation::apply_azure_openai_runtime()?;
            let multi = provider::MultiProvider::new();
            if let Some(model) = model
                && let Err(error) = multi.set_model(&model)
            {
                eprintln!("Warning: failed to set model '{model}': {error}");
            }
            Arc::new(multi)
        }
        LoginProviderTarget::OpenAiCompatible(profile) => {
            disable_subscription_runtime_mode();
            apply_openai_compatible_profile_env(Some(profile));
            let multi = provider::MultiProvider::new();
            let resolved = resolve_openai_compatible_profile(profile);
            crate::provider::activation::apply_openai_compatible_runtime(
                resolved.default_model.clone(),
            )?;
            if let Some(model) = resolved.default_model.as_deref()
                && let Err(error) = multi.set_model(model)
            {
                eprintln!("Warning: failed to set model '{model}': {error}");
            }
            Arc::new(multi)
        }
        LoginProviderTarget::Cursor => {
            disable_subscription_runtime_mode();
            clear_initial_model_provider();
            crate::env::set_var("JCODE_ACTIVE_PROVIDER", "cursor");
            Arc::new(jcode_provider_cursor_runtime::CursorCliProvider::new())
        }
        LoginProviderTarget::Copilot => {
            disable_subscription_runtime_mode();
            Arc::new(provider::MultiProvider::new())
        }
        LoginProviderTarget::Gemini => {
            disable_subscription_runtime_mode();
            clear_initial_model_provider();
            crate::env::set_var("JCODE_ACTIVE_PROVIDER", "gemini");
            Arc::new(jcode_provider_gemini_runtime::GeminiProvider::new())
        }
        LoginProviderTarget::Antigravity => {
            disable_subscription_runtime_mode();
            clear_initial_model_provider();
            crate::env::set_var("JCODE_ACTIVE_PROVIDER", "antigravity");
            Arc::new(jcode_provider_antigravity_runtime::AntigravityProvider::new())
        }
        LoginProviderTarget::Google => {
            anyhow::bail!("Google login cannot be used as a model provider bootstrap");
        }
    };

    Ok(runtime)
}

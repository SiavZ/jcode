// Purpose: Hold the provider choice registry and build the first provider and tool registry of a process.
// Invariants: The serverless gateway is checked before any local provider.
// Outbound module/file tree:
// src/cli/provider_init.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/external_auth.rs
// ├── crates/jcode-base/src/provider/activation.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-base/src/subscription_catalog.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// ├── src/cli/login_provider_menu.rs
// ├── src/cli/output.rs
// ├── src/cli/provider_init/api_key_consent.rs
// ├── src/cli/provider_init/auto_detection.rs
// ├── src/cli/provider_init/choice.rs
// ├── src/cli/provider_init/login_bootstrap.rs
// ├── src/cli/provider_init/login_mapping.rs
// ├── src/cli/provider_init/oauth_consent.rs
// ├── src/cli/provider_init/serverless_gateway.rs
// ├── src/cli/provider_init_gateway_tests.rs
// ├── src/cli/provider_init_startup.rs
// └── src/cli/provider_init_tests.rs
use anyhow::Result;
use std::sync::{Arc, OnceLock};

use crate::auth;
use crate::provider;
use crate::provider::Provider;
use crate::provider_catalog::{
    LoginProviderDescriptor, LoginProviderTarget, OpenAiCompatibleProfile,
    apply_openai_compatible_profile_env, force_apply_openai_compatible_profile_env,
    resolve_openai_compatible_profile,
};
use crate::tool;

use super::output;

pub(crate) use crate::external_auth::maybe_run_external_auth_auto_import_flow;

mod api_key_consent;
mod auto_detection;
mod choice;
mod login_bootstrap;
mod login_mapping;
mod oauth_consent;
mod serverless_gateway;

pub(super) use api_key_consent::ensure_external_api_key_auth_allowed_for_explicit_choice;
use api_key_consent::{
    ensure_anthropic_api_auth_allowed_for_explicit_choice,
    maybe_enable_external_api_key_auth_for_auto,
};
use auto_detection::{
    AutoProviderAvailability, detect_auto_provider_flags, maybe_enable_compat_provider_for_auto,
};
pub use choice::ProviderChoice;
pub use login_bootstrap::login_and_bootstrap_provider;
pub use login_mapping::{
    choice_for_login_provider, login_provider_choice_mappings, login_provider_for_choice,
    profile_for_choice,
};
use oauth_consent::{
    ensure_antigravity_auth_allowed_for_explicit_choice,
    ensure_claude_auth_allowed_for_explicit_choice,
    ensure_copilot_auth_allowed_for_explicit_choice,
    ensure_cursor_auth_allowed_for_explicit_choice, ensure_gemini_auth_allowed_for_explicit_choice,
    ensure_openai_auth_allowed_for_explicit_choice, maybe_enable_claude_auth_for_auto,
    maybe_enable_copilot_auth_for_auto, maybe_enable_cursor_auth_for_auto,
    maybe_enable_gemini_auth_for_auto, maybe_enable_legacy_codex_auth_for_auto,
};
use serverless_gateway::gateway_provider_if_requested;

/// `JCODE_OPENROUTER_MODEL` as set by the user when the process started.
///
/// Provider init clears and rewrites the `JCODE_OPENROUTER_*` env slots for
/// whichever runtime it activates, so by the time the OpenRouter runtime reads
/// the variable a user-supplied value is already gone. Snapshot it first.
static USER_OPENROUTER_MODEL: OnceLock<Option<String>> = OnceLock::new();

/// Called once from `startup::run` before any provider init. Entry points
/// that skip startup (unit tests, embedded flows) never consult the snapshot.
pub fn capture_user_openrouter_model_env() {
    let _ = USER_OPENROUTER_MODEL.set(
        jcode_env::var("JCODE_OPENROUTER_MODEL")
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty()),
    );
}

fn user_openrouter_model_env() -> Option<&'static str> {
    USER_OPENROUTER_MODEL.get()?.as_deref()
}

/// Model to use when the caller passed no `--model`: the user's
/// `JCODE_OPENROUTER_MODEL`, but only for runtimes that variable targets
/// (OpenRouter and OpenAI-compatible profiles).
fn env_model_for_choice(choice: &ProviderChoice) -> Option<&'static str> {
    env_model_for_choice_from(choice, user_openrouter_model_env())
}

fn env_model_for_choice_from<'a>(
    choice: &ProviderChoice,
    env_model: Option<&'a str>,
) -> Option<&'a str> {
    if matches!(choice, ProviderChoice::Openrouter) || profile_for_choice(choice).is_some() {
        env_model
    } else {
        None
    }
}

#[path = "login_provider_menu.rs"]
mod login_provider_menu;
pub use login_provider_menu::{
    parse_login_provider_selection_input, prompt_login_provider_selection,
    prompt_login_provider_selection_optional, render_login_provider_selection_menu,
};

pub fn select_initial_model_provider(provider_key: &str) {
    crate::provider::activation::select_initial_runtime_provider_key(provider_key);
}

pub fn clear_initial_model_provider() {
    crate::provider::activation::clear_initial_runtime_provider();
}

/// A CLI provider choice for a dual-auth backend is also a credential choice.
/// Pin it through the provider's credential-mode API
/// so `--provider anthropic-api` cannot remain in Auto mode and prefer a stored
/// Claude OAuth credential over `ANTHROPIC_API_KEY` (and likewise for OpenAI).
fn explicit_credential_mode(choice: &ProviderChoice) -> Option<provider::CredentialMode> {
    match choice {
        ProviderChoice::AnthropicApi | ProviderChoice::OpenaiApi => {
            Some(provider::CredentialMode::ApiKey)
        }
        _ => None,
    }
}

pub(super) fn disable_subscription_runtime_mode() {
    crate::subscription_catalog::clear_runtime_env();
}

fn disable_subscription_runtime_mode_preserving_active_provider_profile() {
    if jcode_env::var_os("JCODE_PROVIDER_PROFILE_ACTIVE").is_some()
        || jcode_env::var_os("JCODE_NAMED_PROVIDER_PROFILE").is_some()
    {
        crate::env::remove_var(crate::subscription_catalog::JCODE_SUBSCRIPTION_ACTIVE_ENV);
    } else {
        disable_subscription_runtime_mode();
    }
}

pub fn apply_login_provider_profile_env(provider: LoginProviderDescriptor) {
    // #712: the arms below clear an explicitly selected named profile, which
    // made auth-test probe (and false-negative) the generic compatible slot.
    if jcode_env::var_os("JCODE_NAMED_PROVIDER_PROFILE").is_some() {
        return;
    }
    match provider.target {
        LoginProviderTarget::OpenAiCompatible(profile) => {
            force_apply_openai_compatible_profile_env(Some(profile));
            // Bootstrap login still spawns the daemon with `--provider auto`. Mark the
            // just-selected compatible provider as active so the child process does
            // not clear these inherited runtime vars before credential detection.
            crate::env::set_var("JCODE_PROVIDER_PROFILE_ACTIVE", "1");
        }
        LoginProviderTarget::AutoImport | LoginProviderTarget::Google => {}
        _ => {
            // A later non-compatible login selection must not inherit a stale
            // compatible-provider profile from an earlier bootstrap/login path.
            force_apply_openai_compatible_profile_env(None);
        }
    }
}

fn resolved_profile_default_model(profile: OpenAiCompatibleProfile) -> Option<String> {
    resolve_openai_compatible_profile(profile).default_model
}

pub async fn init_provider(
    choice: &ProviderChoice,
    model: Option<&str>,
) -> Result<Arc<dyn provider::Provider>> {
    init_provider_with_options(choice, model, true, true, false).await
}

/// Provider init for one-shot `jcode run`. Unlike interactive startup, a
/// requested model that cannot be applied is an error: silently answering
/// with a different model is worse than failing for a scripted run.
pub async fn init_provider_for_run(
    choice: &ProviderChoice,
    model: Option<&str>,
    allow_login_bootstrap: bool,
    pins: &std::collections::BTreeMap<String, crate::provider::AccountPin>,
) -> Result<Arc<dyn provider::Provider>> {
    if let Some(provider) = gateway_provider_if_requested(choice, model).await? {
        for kind in crate::provider::AccountProviderKind::ALL {
            if let Some(pin) = pins.get(kind.key()) {
                provider.set_account_pin(kind, Some(pin.clone()))?;
            }
        }
        return Ok(provider);
    }
    init_provider_with_model_policy(
        choice,
        model,
        false,
        allow_login_bootstrap,
        false,
        true,
        pins,
    )
    .await
}

/// A daemon must expose account and sign-in APIs before credentials exist.
/// Only auto-detection defers authentication; explicit provider errors remain fatal.
pub async fn init_provider_for_serve(
    choice: &ProviderChoice,
    model: Option<&str>,
) -> Result<Arc<dyn provider::Provider>> {
    if let Some(provider) = gateway_provider_if_requested(choice, model).await? {
        return Ok(provider);
    }
    init_provider_with_options(choice, model, true, false, true).await
}

pub async fn init_provider_quiet(
    choice: &ProviderChoice,
    model: Option<&str>,
) -> Result<Arc<dyn provider::Provider>> {
    if let Some(provider) = gateway_provider_if_requested(choice, model).await? {
        return Ok(provider);
    }
    init_provider_with_options(choice, model, false, true, false).await
}

pub async fn init_provider_for_validation(
    choice: &ProviderChoice,
    model: Option<&str>,
) -> Result<Arc<dyn provider::Provider>> {
    init_provider_with_options(choice, model, false, false, false).await
}

async fn init_provider_with_options(
    choice: &ProviderChoice,
    model: Option<&str>,
    show_init_messages: bool,
    allow_login_bootstrap: bool,
    allow_deferred_auth: bool,
) -> Result<Arc<dyn provider::Provider>> {
    if let Some(provider) = gateway_provider_if_requested(choice, model).await? {
        return Ok(provider);
    }
    init_provider_with_model_policy(
        choice,
        model,
        show_init_messages,
        allow_login_bootstrap,
        allow_deferred_auth,
        false,
        &Default::default(),
    )
    .await
}

#[path = "provider_init_startup.rs"]
mod startup_policy;
use startup_policy::init_provider_with_model_policy;

pub async fn init_provider_and_registry(
    choice: &ProviderChoice,
    model: Option<&str>,
) -> Result<(Arc<dyn provider::Provider>, tool::Registry)> {
    let provider = init_provider(choice, model).await?;
    let registry = tool::Registry::new(provider.clone()).await;
    Ok((provider, registry))
}

pub async fn init_provider_and_registry_for_validation(
    choice: &ProviderChoice,
    model: Option<&str>,
) -> Result<(Arc<dyn provider::Provider>, tool::Registry)> {
    let provider = init_provider_for_validation(choice, model).await?;
    let registry = tool::Registry::new(provider.clone()).await;
    Ok((provider, registry))
}

#[cfg(test)]
#[path = "provider_init_gateway_tests.rs"]
mod gateway_tests;
#[cfg(test)]
#[path = "provider_init_tests.rs"]
mod tests;

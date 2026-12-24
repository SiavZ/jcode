// Purpose: Validate a direct key login, save the default provider and tell the running server.
// Invariants: A server that cannot be told never fails the login. An existing default provider choice is respected.
// Outbound module/file tree:
// src/cli/login/after_login.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── external: std [runtime]
// ├── src/cli/auth_test.rs
// ├── src/cli/commands.rs
// └── src/cli/login.rs
use super::*;

pub(super) fn target_accepts_api_key(target: LoginProviderTarget) -> bool {
    match target {
        LoginProviderTarget::ClaudeApiKey
        | LoginProviderTarget::OpenAiApiKey
        | LoginProviderTarget::OpenRouter
        | LoginProviderTarget::Bedrock
        | LoginProviderTarget::Azure
        | LoginProviderTarget::Cursor
        | LoginProviderTarget::Gemini => true,
        LoginProviderTarget::OpenAiCompatible(profile) => {
            profile.id != crate::provider_catalog::MUSE_SUBSCRIPTION_PROFILE.id
        }
        _ => false,
    }
}

/// Validate and announce a key login that bypassed the provider-target match.
pub(super) async fn finish_direct_key_login(
    provider: LoginProviderDescriptor,
    options: &LoginOptions,
    result: Result<()>,
) -> Result<()> {
    result?;
    auth::AuthStatus::invalidate_cache();
    if !options.no_validate {
        if options.json {
            crate::cli::auth_test::run_post_login_validation_quiet(provider).await?;
        } else {
            crate::cli::commands::run_post_login_validation(provider).await?;
        }
    }
    maybe_persist_default_provider_after_login(provider, options);
    notify_running_server_auth_changed_best_effort(Some(provider.id)).await;
    Ok(())
}

pub(super) fn maybe_persist_default_provider_after_login(
    provider: LoginProviderDescriptor,
    options: &LoginOptions,
) {
    let cfg = crate::config::Config::load();
    if cfg.provider.default_provider.is_some() {
        return;
    }

    let provider_id =
        crate::provider::MultiProvider::config_default_provider_for_login_provider(provider);
    let Some(provider_id) = provider_id else {
        return;
    };

    let suggested_model = match provider.target {
        LoginProviderTarget::OpenAiCompatible(profile) => options
            .openai_compatible_default_model
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToString::to_string)
            .or_else(|| resolve_openai_compatible_profile(profile).default_model),
        _ => None,
    };

    let model_to_save = cfg
        .provider
        .default_model
        .as_deref()
        .or(suggested_model.as_deref());

    if let Err(err) = crate::config::Config::set_default_model(model_to_save, Some(provider_id)) {
        crate::logging::warn(&format!(
            "Failed to save {} as the default provider after login: {}",
            provider_id, err
        ));
    }
}

/// Best-effort: tell a running jcode server that on-disk auth has changed so it
/// can hot-initialize any newly-configured providers. No-op if no server is running.
pub(super) async fn notify_running_server_auth_changed_best_effort(provider: Option<&str>) {
    let Ok(mut client) = crate::server::Client::connect().await else {
        crate::logging::auth_event(
            "auth_changed_notify_skipped",
            "server",
            &[("reason", "no_running_server")],
        );
        return;
    };
    // Wait for the server's verdict. It used to reject this lone request
    // (no Subscribe) while login still logged it as sent.
    match client
        .notify_auth_changed_and_wait(provider, std::time::Duration::from_secs(10))
        .await
    {
        Ok(()) => crate::logging::auth_event("auth_changed_notify_applied", "server", &[]),
        Err(err) => {
            let reason = err.to_string();
            crate::logging::auth_event(
                "auth_changed_notify_failed",
                "server",
                &[("reason", reason.as_str())],
            );
            eprintln!(
                "Warning: the running jcode server did not confirm the new login ({reason}). \
                 Open sessions may keep the previous account until restarted."
            );
        }
    }
}

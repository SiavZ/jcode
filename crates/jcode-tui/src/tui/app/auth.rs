// Purpose: Register provider flows, replace pending attempts and record browser preflight guidance.
// Invariants: Retire superseded attempts before recording the new login and suppress browser launch in tests.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/auth.rs
// ├── crates/jcode-base/src/auth/account_store.rs
// ├── crates/jcode-base/src/auth/lifecycle.rs
// ├── crates/jcode-base/src/auth/login_diagnostics.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/auth/activation.rs
// ├── crates/jcode-tui/src/tui/app/auth/auth_copilot.rs
// ├── crates/jcode-tui/src/tui/app/auth/auth_events.rs
// ├── crates/jcode-tui/src/tui/app/auth/auth_muse.rs
// ├── crates/jcode-tui/src/tui/app/auth/azure.rs
// ├── crates/jcode-tui/src/tui/app/auth/claude_oauth.rs
// ├── crates/jcode-tui/src/tui/app/auth/compatible_activation.rs
// ├── crates/jcode-tui/src/tui/app/auth/completion.rs
// ├── crates/jcode-tui/src/tui/app/auth/external_import.rs
// ├── crates/jcode-tui/src/tui/app/auth/google_oauth.rs
// ├── crates/jcode-tui/src/tui/app/auth/grok_build.rs
// ├── crates/jcode-tui/src/tui/app/auth/jcode_account.rs
// ├── crates/jcode-tui/src/tui/app/auth/key_detection.rs
// ├── crates/jcode-tui/src/tui/app/auth/key_prompts.rs
// ├── crates/jcode-tui/src/tui/app/auth/login_input.rs
// ├── crates/jcode-tui/src/tui/app/auth/logout.rs
// ├── crates/jcode-tui/src/tui/app/auth/openai_oauth.rs
// ├── crates/jcode-tui/src/tui/app/auth/profile_input.rs
// ├── crates/jcode-tui/src/tui/app/auth/providers.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_commands.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_management.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker.rs
// ├── crates/jcode-tui/src/tui/app/auth_claude_cli.rs
// ├── crates/jcode-tui/src/tui/app/auth_login_exchange.rs
// ├── crates/jcode-tui/src/tui/app/auth_progress.rs
// ├── crates/jcode-tui/src/tui/app/auth_subscription_status.rs
// ├── crates/jcode-tui/src/tui/app/auth_tests.rs
// ├── crates/jcode-tui/src/tui/app/auth_types.rs
// ├── crates/jcode-tui/src/tui/app/helpers.rs
// ├── crates/jcode-tui/src/tui/app/saved_account_route_tests.rs
// └── external: anyhow [test]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/auth.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/auth/auth_copilot.rs
// ├── crates/jcode-tui/src/tui/app/auth/auth_copilot_tests.rs
// ├── crates/jcode-tui/src/tui/app/auth/auth_muse.rs
// ├── crates/jcode-tui/src/tui/app/auth/claude_oauth.rs
// ├── crates/jcode-tui/src/tui/app/auth/google_oauth.rs
// ├── crates/jcode-tui/src/tui/app/auth/grok_build.rs
// ├── crates/jcode-tui/src/tui/app/auth/jcode_account.rs
// ├── crates/jcode-tui/src/tui/app/auth/key_prompts.rs
// ├── crates/jcode-tui/src/tui/app/auth/login_input.rs
// ├── crates/jcode-tui/src/tui/app/auth/openai_oauth.rs
// ├── crates/jcode-tui/src/tui/app/auth_antigravity_cli.rs
// ├── crates/jcode-tui/src/tui/app/auth_claude_cli.rs
// ├── crates/jcode-tui/src/tui/app/auth_login_exchange.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/poll.rs
// ├── crates/jcode-tui/src/tui/app/auth_tests.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud/failure.rs
// ├── crates/jcode-tui/src/tui/app/completion_navigation.rs
// ├── crates/jcode-tui/src/tui/app/navigation/targets.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_serverless_part_01.rs
// ├── crates/jcode-tui/src/tui/app/remote.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/accounts.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/enter.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/model_commands.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/errors.rs
// ├── crates/jcode-tui/src/tui/app/remote/terminal.rs
// ├── crates/jcode-tui/src/tui/app/saved_account_route_tests.rs
// ├── crates/jcode-tui/src/tui/app/shared_names.rs
// └── crates/jcode-tui/src/tui/app/tests/oauth_login_progress.rs
#[path = "auth_claude_cli.rs"]
pub(super) mod claude_cli;
#[path = "auth_login_exchange.rs"]
mod login_exchange;

#[path = "auth_subscription_status.rs"]
mod subscription_status;

#[path = "auth_account_management.rs"]
mod auth_account_management;

#[path = "auth_account_commands.rs"]
mod auth_account_commands;
#[path = "auth_account_picker.rs"]
mod auth_account_picker;
#[path = "auth/auth_copilot.rs"]
mod auth_copilot;
#[path = "auth/auth_events.rs"]
pub(super) mod auth_events;
#[path = "auth/auth_muse.rs"]
pub(super) mod auth_muse;
#[path = "auth_progress.rs"]
pub(crate) mod auth_progress;

/// Attempt-scoped Muse event helpers shared with the remote event forwarder.
pub(super) use auth_muse as auth_muse_helpers;
#[path = "auth_types.rs"]
mod auth_types;

pub(crate) use self::auth_account_commands::{
    account_command_from_inline_action, account_command_from_picker, execute_account_command_local,
    execute_account_command_remote, handle_account_command_remote, handle_auth_command,
    handle_ssh_usage_command_remote, requests_account_center, resolve_account_provider_descriptor,
    same_account_command, save_openai_fast_setting_local,
};

pub(super) use self::auth_types::{
    AccountCommand, AccountFailoverMode, PendingAccountInput, PendingLogin,
};
mod activation;
mod azure;
mod claude_oauth;
mod compatible_activation;
mod completion;
mod external_import;
mod google_oauth;
mod grok_build;
mod jcode_account;
mod key_detection;
mod key_prompts;
mod login_input;
mod logout;
mod openai_oauth;
mod profile_input;
mod providers;
use super::*;
use std::sync::Arc;

#[cfg(test)]
fn saved_account_route_selection(
    provider_id: &str,
    label: &str,
    current_provider: &str,
    current_model: &str,
    configured_default: Option<&str>,
) -> anyhow::Result<crate::provider::RouteSelection> {
    if !matches!(provider_id, "claude" | "openai") {
        anyhow::bail!("Saved OAuth accounts are not supported for provider {provider_id}");
    }
    let (runtime_key, provider_label, method) = if provider_id == "claude" {
        (
            crate::provider::RuntimeKey::ClaudeOAuth,
            "Claude",
            "claude-oauth",
        )
    } else {
        (
            crate::provider::RuntimeKey::OpenAIOAuth,
            "OpenAI",
            "openai-oauth",
        )
    };
    let same_provider = current_provider.eq_ignore_ascii_case(provider_label)
        || (provider_id == "claude" && current_provider.eq_ignore_ascii_case("anthropic"));
    let configured_model = configured_default
        .and_then(|spec| {
            jcode_provider_core::selection::explicit_model_provider_prefix(spec.trim())
        })
        .filter(|(provider, _, _)| {
            matches!(
                (provider_id, provider),
                ("claude", jcode_provider_core::ActiveProvider::Claude)
                    | ("openai", jcode_provider_core::ActiveProvider::OpenAI)
            )
        })
        .map(|(_, _, model)| model.trim())
        .filter(|model| !model.is_empty());
    let model = if same_provider && !current_model.trim().is_empty() {
        current_model
    } else {
        configured_model
            .or_else(|| crate::auth::lifecycle::default_model_for_provider(provider_id))
            .ok_or_else(|| anyhow::anyhow!("No default model is configured for {provider_label}"))?
    };
    Ok(crate::provider::RouteSelection {
        model: model.to_string(),
        runtime_key,
        api_method: format!("{method}@{label}"),
        provider_label: provider_label.to_string(),
        detail: format!(
            "Saved account {}",
            crate::auth::account_store::provider_account_name(provider_id, label)
        ),
    })
}

#[cfg(test)]
#[path = "saved_account_route_tests.rs"]
mod saved_account_route_tests;

impl App {
    pub(super) fn open_auth_browser(url: &str) -> bool {
        // Honors --no-browser/NO_BROWSER/JCODE_NO_BROWSER and never opens real
        // browser windows from test binaries (login flows are exercised by TUI
        // tests; without this guard a test run pops OAuth pages on the
        // developer's desktop).
        super::helpers::open_path_or_url_detached(url).is_ok()
    }

    fn record_oauth_preflight(
        provider_id: &str,
        browser_opened: bool,
        callback_target: Option<&str>,
        callback_available: Option<bool>,
    ) -> String {
        let mut notices = Vec::new();
        if !browser_opened {
            crate::telemetry::record_auth_surface_blocked_reason(
                provider_id,
                "oauth",
                crate::auth::login_diagnostics::AuthFailureReason::BrowserOpenFailed.label(),
            );
            notices.push("This machine could not open a browser automatically.".to_string());
        }
        if matches!(callback_available, Some(false)) {
            crate::telemetry::record_auth_surface_blocked_reason(
                provider_id,
                "oauth",
                crate::auth::login_diagnostics::AuthFailureReason::CallbackPortUnavailable.label(),
            );
            if let Some(target) = callback_target {
                notices.push(format!(
                    "Local callback target {} is unavailable, so jcode is using manual-safe paste completion instead.",
                    target
                ));
            } else {
                notices.push(
                    "The local callback listener is unavailable, so jcode is using manual-safe paste completion instead."
                        .to_string(),
                );
            }
        }
        if !notices.is_empty() {
            notices.push(format!(
                "If login still fails, run jcode auth doctor {} for a guided diagnosis.",
                provider_id
            ));
        }
        notices.join("\n")
    }

    pub(super) fn begin_pending_login(&mut self, pending: PendingLogin) {
        if let Some(previous) = self.pending_login.as_ref().cloned() {
            previous.cancel_copilot();
            previous.cancel_saved_attempt();
            self.cancel_claude_cli_selection(&previous);
        }
        if let Some((provider, method)) = pending.telemetry_context() {
            crate::telemetry::record_auth_started(&provider, &method);
        }
        self.pending_login = Some(pending);
    }

    pub(in crate::tui::app) fn cancel_claude_cli_selection(&mut self, pending: &PendingLogin) {
        if let PendingLogin::ClaudeCli {
            flow, cancelled, ..
        } = pending
        {
            cancelled.store(true, std::sync::atomic::Ordering::Release);
            if let Err(error) = flow.cancel() {
                crate::logging::debug(&format!("Could not retire Claude login: {error}"));
            }
            if self.is_remote {
                self.claude_cli_controls
                    .cancellations
                    .push_back(flow.attempt.clone());
            }
        }
    }
}

#[cfg(test)]
fn save_tui_openai_compatible_api_base(
    api_base: &str,
) -> anyhow::Result<crate::provider_catalog::ResolvedOpenAiCompatibleProfile> {
    let trimmed = api_base.trim();
    if !trimmed.is_empty() {
        let normalized = crate::provider_catalog::normalize_api_base(trimmed).ok_or_else(|| {
            anyhow::anyhow!("OpenAI-compatible API base must be https://..., or http:// with a localhost/.local name or a bare IP address.")
        })?;
        crate::provider_catalog::save_env_value_to_env_file(
            "JCODE_OPENAI_COMPAT_API_BASE",
            crate::provider_catalog::OPENAI_COMPAT_PROFILE.env_file,
            Some(&normalized),
        )?;
    }
    Ok(crate::provider_catalog::resolve_openai_compatible_profile(
        crate::provider_catalog::OPENAI_COMPAT_PROFILE,
    ))
}

#[cfg(test)]
fn save_tui_openai_compatible_key(
    profile: crate::provider_catalog::OpenAiCompatibleProfile,
    key: &str,
) -> anyhow::Result<crate::provider_catalog::ResolvedOpenAiCompatibleProfile> {
    let resolved = crate::provider_catalog::resolve_openai_compatible_profile(profile);
    if resolved.requires_api_key {
        crate::provider_catalog::save_env_value_to_env_file(
            crate::provider_catalog::OPENAI_COMPAT_LOCAL_ENABLED_ENV,
            &resolved.env_file,
            None,
        )?;
        crate::provider_catalog::save_named_api_key(
            &resolved.env_file,
            &resolved.api_key_env,
            key.trim(),
        )?;
    } else {
        crate::provider_catalog::save_env_value_to_env_file(
            crate::provider_catalog::OPENAI_COMPAT_LOCAL_ENABLED_ENV,
            &resolved.env_file,
            Some("1"),
        )?;
        if key.trim().is_empty() {
            crate::provider_catalog::save_env_value_to_env_file(
                &resolved.api_key_env,
                &resolved.env_file,
                None,
            )?;
        } else {
            crate::provider_catalog::save_named_api_key(
                &resolved.env_file,
                &resolved.api_key_env,
                key.trim(),
            )?;
        }
    }
    Ok(resolved)
}

fn looks_like_oauth_callback_input(input: &str) -> bool {
    let input = input.trim();
    input.starts_with("http://")
        || input.starts_with("https://")
        || input.starts_with('?')
        || input.contains("code=")
        || input.contains("state=")
}

fn antigravity_input_requires_state_validation(input: &str, expected_state: Option<&str>) -> bool {
    expected_state.is_some() && looks_like_oauth_callback_input(input)
}

#[cfg(test)]
#[path = "auth_tests.rs"]
mod tests;

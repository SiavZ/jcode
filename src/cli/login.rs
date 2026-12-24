// Purpose: Run one provider login, validate it and make the result usable.
// Invariants: Explicit scriptable flags win over the automatic fallback. JSON callers get the quiet validation.
// Outbound module/file tree:
// src/cli/login.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/claude_cli_completion.rs
// ├── crates/jcode-base/src/auth/google.rs
// ├── crates/jcode-base/src/auth/login_diagnostics.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── crates/jcode-terminal-prompt/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// ├── src/cli/auth_test.rs
// ├── src/cli/commands.rs
// ├── src/cli/login/after_login.rs
// ├── src/cli/login/azure.rs
// ├── src/cli/login/claude_cli.rs
// ├── src/cli/login/claude_code_instance.rs
// ├── src/cli/login/copilot_host.rs
// ├── src/cli/login/device_login.rs
// ├── src/cli/login/existing_key_notice.rs
// ├── src/cli/login/gemini.rs
// ├── src/cli/login/google.rs
// ├── src/cli/login/jcode_device.rs
// ├── src/cli/login/native_reuse.rs
// ├── src/cli/login/native_stage_tests.rs
// ├── src/cli/login/next_step.rs
// ├── src/cli/login/openai_compatible.rs
// ├── src/cli/login/options.rs
// ├── src/cli/login/presenter.rs
// ├── src/cli/login/scriptable.rs
// ├── src/cli/login/tests.rs
// ├── src/cli/login/vendor_flows.rs
// ├── src/cli/login_key_flows.rs
// └── src/cli/provider_init.rs
use anyhow::{Context, Result};
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};

use crate::auth;
use crate::provider_catalog::{
    LoginProviderDescriptor, LoginProviderTarget, OPENAI_COMPAT_LOCAL_ENABLED_ENV,
    OpenAiCompatibleProfile, resolve_openai_compatible_profile,
};

use super::provider_init::{ProviderChoice, login_provider_for_choice};
use crate::provider_catalog::save_named_api_key;

mod after_login;
mod azure;
mod claude_cli;
mod claude_code_instance;
mod copilot_host;
mod device_login;
mod existing_key_notice;
mod gemini;
mod google;
mod jcode_device;
use claude_cli::*;
mod next_step;
mod openai_compatible;
mod options;
mod scriptable;
mod vendor_flows;
use after_login::{
    maybe_persist_default_provider_after_login, notify_running_server_auth_changed_best_effort,
    target_accepts_api_key,
};
use azure::login_azure_flow;
use claude_code_instance::login_claude_code_instance_flow;
use gemini::{login_gemini_api_key_flow, login_gemini_flow};
use google::*;
use openai_compatible::login_openai_compatible_flow;
pub use options::LoginOptions;
pub(crate) use options::parse_login_flow_id;
use options::{LoginFlowOutcome, ProvidedAuthInput};
use scriptable::*;
pub(crate) use vendor_flows::run_jcode_account_login;
use vendor_flows::{
    login_antigravity_flow, login_cursor_flow, login_grok_build_flow, login_jcode_flow,
    login_openai_flow, maybe_open_browser,
};

#[allow(deprecated)]
pub async fn run_login(
    choice: &ProviderChoice,
    account_label: Option<&str>,
    options: LoginOptions,
) -> Result<()> {
    options.validate()?;
    if options.claude_code && login_provider_for_choice(choice).is_none() {
        anyhow::bail!("--claude-code requires --provider claude.");
    }
    if options.copilot_enterprise_url.is_some() {
        anyhow::ensure!(
            *choice == ProviderChoice::Copilot,
            "--enterprise-url / --github-host requires --provider copilot."
        );
    }
    if let Some(provider) = login_provider_for_choice(choice) {
        return run_login_provider(provider, account_label, options).await;
    }

    match choice {
        ProviderChoice::Auto => {
            if options.uses_scriptable_flow()? {
                anyhow::bail!(
                    "Scriptable login flags require an explicit provider. Use `jcode login --provider <provider> ...`."
                );
            }
            if options.supplies_api_key() {
                return login_auto_api_key_flow(&options).await;
            }
            crate::telemetry::record_setup_step_once("login_picker_opened");
            let providers = crate::provider_catalog::cli_login_providers();
            if !io::stdin().is_terminal() {
                anyhow::bail!(
                    "`jcode login --provider auto` requires an interactive terminal. Use `jcode login --provider <provider>` in non-interactive mode."
                );
            }
            if let Some(imported) =
                super::provider_init::maybe_run_external_auth_auto_import_flow().await?
                && imported > 0
            {
                eprintln!("\nImported {} existing auth source(s).", imported);
                notify_running_server_auth_changed_best_effort(None).await;
                return Ok(());
            }
            match super::provider_init::prompt_login_provider_selection_optional(
                &providers,
                "Choose a provider to log in:",
            )? {
                Some(provider) => run_login_provider(provider, account_label, options).await?,
                None => eprintln!("Login skipped."),
            }
        }
        _ => unreachable!("handled above"),
    }
    Ok(())
}

pub async fn run_login_provider(
    provider: LoginProviderDescriptor,
    account_label: Option<&str>,
    options: LoginOptions,
) -> Result<()> {
    options.validate()?;
    validate_claude_code_method(provider, account_label, &options)?;
    anyhow::ensure!(
        options.copilot_enterprise_url.is_none() || provider.target == LoginProviderTarget::Copilot,
        "--enterprise-url / --github-host requires --provider copilot."
    );
    if options.cancel {
        return cancel_scriptable_login(provider, &options);
    }
    crate::telemetry::record_provider_selected(provider.id);
    crate::telemetry::record_auth_started(provider.id, provider.auth_kind.label());
    if options.supplies_api_key() && !target_accepts_api_key(provider.target) {
        anyhow::bail!(
            "{} uses OAuth/device login and does not accept --api-key. Use --print-auth-url --json for agent-driven login.",
            provider.display_name
        );
    }
    // Gemini takes a key or OAuth. A supplied key never starts an auth URL flow.
    let gemini_key = provider.target == LoginProviderTarget::Gemini && options.supplies_api_key();
    let explicit_scriptable_flow = !gemini_key && options.uses_scriptable_flow()?;
    // Google setup is an interactive wizard. On a terminal it must run even
    // with --no-browser (it prints each URL), otherwise a first-time user
    // with no OAuth client is sent to a flow that can only fail.
    let google_wizard = provider.target == LoginProviderTarget::Google
        && !explicit_scriptable_flow
        && io::stdin().is_terminal()
        && options.google_client_json.is_none()
        && (options.google_setup || auth::google::load_credentials().is_err());
    let auto_scriptable_reason = if explicit_scriptable_flow || google_wizard || gemini_key {
        None
    } else {
        auto_scriptable_flow_reason(provider, &options, io::stdin().is_terminal())
    };
    crate::logging::auth_event(
        "login_flow_resolved",
        provider.id,
        &[
            ("method", provider.auth_kind.label()),
            (
                "scriptable",
                if explicit_scriptable_flow || auto_scriptable_reason.is_some() {
                    "true"
                } else {
                    "false"
                },
            ),
            (
                "auto_scriptable_reason",
                auto_scriptable_reason.unwrap_or("none"),
            ),
            (
                "has_account_label",
                if account_label.is_some() {
                    "true"
                } else {
                    "false"
                },
            ),
        ],
    );
    let login_result = if explicit_scriptable_flow {
        run_scriptable_login_provider(provider, account_label, &options).await
    } else if let Some(reason) = auto_scriptable_reason {
        crate::telemetry::record_auth_surface_blocked_reason(
            provider.id,
            provider.auth_kind.label(),
            reason,
        );
        if !options.json {
            eprintln!(
                "Detected a manual-safe login environment for {}. Starting the auth URL flow instead of browser-first login.",
                provider.display_name
            );
        }
        if provider.target == LoginProviderTarget::Google
            && !auth::browser_suppressed(options.no_browser)
        {
            run_automatic_google_login(provider.id, &options).await
        } else {
            start_scriptable_login(provider, account_label, &options).await
        }
    } else {
        match provider.target {
            LoginProviderTarget::AutoImport => {
                let imported = super::provider_init::maybe_run_external_auth_auto_import_flow()
                    .await?
                    .unwrap_or(0);
                if imported == 0 {
                    anyhow::bail!(
                        "No existing logins were imported. Either none were found, nothing was approved, or validation failed."
                    );
                }
                eprintln!("Imported {} existing auth source(s).", imported);
                Ok(LoginFlowOutcome::Completed)
            }
            LoginProviderTarget::Jcode => login_jcode_flow(options.no_browser)
                .await
                .map(|_| LoginFlowOutcome::Completed),
            LoginProviderTarget::Claude if options.claude_code => {
                let pending = options
                    .claude_code_completion
                    .as_deref()
                    .map(auth::claude_cli_completion::claim)
                    .transpose()?;
                let result = login_claude_code_flow(async {
                    auth::AuthStatus::invalidate_cache();
                    if options.no_validate {
                        Ok(())
                    } else {
                        super::commands::run_post_login_validation(provider).await
                    }
                })
                .await;
                if let (Some(path), Some(attempt)) =
                    (options.claude_code_completion.as_deref(), pending)
                {
                    auth::claude_cli_completion::finish(
                        path,
                        &attempt,
                        result.as_ref().ok().cloned(),
                    )?;
                }
                result.map(|_| LoginFlowOutcome::Completed)
            }
            LoginProviderTarget::Claude => login_claude_flow(account_label, options.no_browser)
                .await
                .map(|_| LoginFlowOutcome::Completed),
            LoginProviderTarget::ClaudeApiKey => {
                login_anthropic_api_key_flow(&options).map(|_| LoginFlowOutcome::Completed)
            }
            LoginProviderTarget::OpenAi => login_openai_flow(account_label, options.no_browser)
                .await
                .map(|_| LoginFlowOutcome::Completed),
            LoginProviderTarget::OpenAiApiKey => {
                login_openai_api_key_flow(&options).map(|_| LoginFlowOutcome::Completed)
            }
            LoginProviderTarget::GrokBuild => login_grok_build_flow(options.no_browser)
                .await
                .map(|_| LoginFlowOutcome::Completed),
            LoginProviderTarget::ClaudeCode => {
                login_claude_code_instance_flow(account_label).map(|_| LoginFlowOutcome::Completed)
            }
            LoginProviderTarget::OpenRouter => {
                login_openrouter_flow(&options).map(|_| LoginFlowOutcome::Completed)
            }
            LoginProviderTarget::Bedrock => {
                login_bedrock_flow(&options).map(|_| LoginFlowOutcome::Completed)
            }
            LoginProviderTarget::Azure => {
                login_azure_flow(&options).map(|_| LoginFlowOutcome::Completed)
            }
            LoginProviderTarget::OpenAiCompatible(profile)
                if profile.id == crate::provider_catalog::MUSE_SUBSCRIPTION_PROFILE.id =>
            {
                device_login::login_muse_subscription_flow(options.no_browser)
                    .await
                    .map(|_| LoginFlowOutcome::Completed)
            }
            LoginProviderTarget::OpenAiCompatible(profile) => {
                login_openai_compatible_flow(&profile, &options)
                    .map(|_| LoginFlowOutcome::Completed)
            }
            LoginProviderTarget::Cursor => {
                login_cursor_flow(&options).map(|_| LoginFlowOutcome::Completed)
            }
            LoginProviderTarget::Copilot => device_login::login_copilot_flow(&options),
            LoginProviderTarget::Gemini if gemini_key => {
                login_gemini_api_key_flow(&options).map(|_| LoginFlowOutcome::Completed)
            }
            LoginProviderTarget::Gemini => login_gemini_flow(options.no_browser)
                .await
                .map(|_| LoginFlowOutcome::Completed),
            LoginProviderTarget::Antigravity => login_antigravity_flow(options.no_browser)
                .await
                .map(|_| LoginFlowOutcome::Completed),
            LoginProviderTarget::Google => login_google_flow(
                options.no_browser,
                options.google_access_tier,
                options.google_services.clone(),
                options.google_setup,
                options.google_client_json.as_deref(),
            )
            .await
            .map(|_| LoginFlowOutcome::Completed),
        }
    };
    let outcome = match login_result {
        Ok(outcome) => outcome,
        Err(err) => {
            let reason =
                crate::auth::login_diagnostics::classify_auth_failure_message(&err.to_string());
            crate::telemetry::record_auth_failed_reason(
                provider.id,
                provider.auth_kind.label(),
                reason.label(),
            );
            crate::logging::auth_event(
                "login_flow_failed",
                provider.id,
                &[
                    ("method", provider.auth_kind.label()),
                    ("reason", reason.label()),
                ],
            );
            return Err(anyhow::anyhow!(
                crate::auth::login_diagnostics::augment_auth_error_message(
                    provider.id,
                    err.to_string(),
                )
            ));
        }
    };
    if matches!(outcome, LoginFlowOutcome::Deferred) {
        crate::logging::auth_event(
            "login_flow_deferred",
            provider.id,
            &[("method", provider.auth_kind.label())],
        );
        return Ok(());
    }
    auth::AuthStatus::invalidate_cache();
    if options.no_validate {
        eprintln!("Skipping post-login provider validation (--no-validate).");
        crate::logging::auth_event(
            "post_login_validation_skipped",
            provider.id,
            &[("reason", "no_validate")],
        );
        maybe_persist_default_provider_after_login(provider, &options);
        notify_running_server_auth_changed_best_effort(Some(provider.id)).await;
        return Ok(());
    }
    // Scriptable callers require exactly one JSON object on stdout. The human
    // validation report belongs only to interactive login, including failures.
    let validation = if options.claude_code {
        Ok(())
    } else if options.json {
        super::auth_test::run_post_login_validation_quiet(provider).await
    } else {
        super::commands::run_post_login_validation(provider).await
    };
    if let Err(err) = validation {
        let error_message = err.to_string();
        let reason = crate::auth::login_diagnostics::classify_auth_failure_message(&error_message);
        crate::telemetry::record_auth_failed_reason(
            provider.id,
            provider.auth_kind.label(),
            reason.label(),
        );
        crate::logging::auth_event(
            "post_login_validation_failed",
            provider.id,
            &[
                ("method", provider.auth_kind.label()),
                ("reason", reason.label()),
            ],
        );
        return Err(anyhow::anyhow!(
            crate::auth::login_diagnostics::augment_auth_error_message(provider.id, error_message)
        ));
    }
    auth::AuthStatus::invalidate_cache();
    crate::logging::auth_event(
        "login_flow_completed",
        provider.id,
        &[
            ("method", provider.auth_kind.label()),
            ("validated", "true"),
        ],
    );
    maybe_persist_default_provider_after_login(provider, &options);
    notify_running_server_auth_changed_best_effort(Some(provider.id)).await;
    Ok(())
}

#[path = "login_key_flows.rs"]
mod key_flows;
use key_flows::*;

pub use jcode_terminal_prompt::read_secret_line;

mod presenter;
pub use presenter::install_terminal_login_presenter;
use presenter::read_line_trimmed;

#[cfg(test)]
mod tests;

#[cfg(test)]
fn reuse_claude_code_native_snapshot(
    file_path: &Path,
    credentials: auth::claude::ClaudeCredentials,
    before_validation: impl FnOnce(),
) -> Result<bool> {
    let trusted = auth::claude::native_source_allowed();
    let expected = auth::claude::native_import_selection()?;
    claude_cli::native_reuse::reuse_claude_code_native_snapshot(
        file_path,
        trusted,
        &expected,
        credentials,
        before_validation,
    )
}
#[cfg(test)]
#[path = "login/native_stage_tests.rs"]
mod native_stage_tests;

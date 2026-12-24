// Purpose: Choose between starting, completing and cancelling a login driven by flags.
// Invariants: A completion uses either --complete or one explicit input, never both.
// Outbound module/file tree:
// src/cli/login/scriptable.rs
// ├── crates/jcode-base/src/auth/google.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── src/cli/login.rs
// ├── src/cli/login/scriptable/complete_device.rs
// ├── src/cli/login/scriptable/complete_oauth.rs
// ├── src/cli/login/scriptable/output.rs
// ├── src/cli/login/scriptable/pending.rs
// └── src/cli/login/scriptable/start.rs
use super::*;

mod complete_device;
mod complete_oauth;
mod output;
mod pending;
mod start;

pub(super) use complete_device::{
    complete_scriptable_copilot_login, complete_scriptable_muse_subscription_login,
};
use complete_oauth::{
    complete_scriptable_claude_login, complete_scriptable_gemini_login,
    complete_scriptable_openai_device_login,
};
pub(super) use complete_oauth::{
    complete_scriptable_google_login, complete_scriptable_openai_login,
};
use output::emit_scriptable_auth_prompt;
#[cfg(test)]
pub(super) use output::scriptable_resume_command;
pub(super) use output::{ScriptableAuthSuccess, emit_scriptable_auth_success};
#[cfg(test)]
pub(super) use pending::pending_login_path_in;
pub(super) use pending::{
    PendingScriptableLogin, PendingScriptableLoginRecord, cancel_scoped_pending_login,
    check_cancellation_marker, clear_pending_login, current_time_ms, load_pending_login,
    lock_pending_login, pending_login_path, persist_pending_login,
};
use pending::{cleanup_stale_pending_login_files, confirm_live_muse_subscription_flow};
pub(super) use start::start_scriptable_login;

pub(super) fn auto_scriptable_flow_reason(
    provider: LoginProviderDescriptor,
    options: &LoginOptions,
    stdin_is_terminal: bool,
) -> Option<&'static str> {
    if options.claude_code
        || options.print_auth_url
        || options.complete
        || options.has_provided_input()
    {
        return None;
    }

    let supports_scriptable = matches!(
        provider.target,
        LoginProviderTarget::Claude
            | LoginProviderTarget::OpenAi
            | LoginProviderTarget::Gemini
            | LoginProviderTarget::Antigravity
            | LoginProviderTarget::Google
            | LoginProviderTarget::Copilot
    ) || matches!(
        provider.target,
        LoginProviderTarget::OpenAiCompatible(profile)
            if profile.id == crate::provider_catalog::MUSE_SUBSCRIPTION_PROFILE.id
    );
    if !supports_scriptable {
        return None;
    }

    if !stdin_is_terminal {
        Some("non_interactive_terminal")
    } else if auth::browser_suppressed(options.no_browser) {
        Some("no_browser_requested")
    } else {
        None
    }
}

pub(super) async fn run_scriptable_login_provider(
    provider: LoginProviderDescriptor,
    account_label: Option<&str>,
    options: &LoginOptions,
) -> Result<LoginFlowOutcome> {
    // `--device-code` on its own: show the code, then wait for approval here.
    if options.device_code && !options.print_auth_url && !options.complete {
        anyhow::ensure!(
            provider.target == LoginProviderTarget::OpenAi,
            "--device-code is only supported for OpenAI."
        );
        start_scriptable_login(provider, account_label, options).await?;
        if !options.json {
            eprintln!("Waiting for you to approve the code...");
        }
        return complete_scriptable_openai_device_login(provider.id, options).await;
    }
    if options.print_auth_url
        || (options.flow_id.is_some() && !options.complete && !options.has_provided_input())
    {
        return start_scriptable_login(provider, account_label, options).await;
    }

    let input = options.resolve_provided_input()?;
    if options.complete && input.is_some() {
        anyhow::bail!(
            "Use either --complete or an explicit --callback-url / --auth-code input, not both."
        );
    }
    complete_scriptable_login(provider, account_label, options, input).await
}

/// Run the normal Google OAuth flow when the caller is noninteractive but a
/// browser is available. The scriptable flow is normally used in that
/// environment to avoid prompts, but Google needs a live localhost callback
/// listener or the browser lands on a confusing connection error page.
pub(super) async fn run_automatic_google_login(
    provider_id: &str,
    options: &LoginOptions,
) -> Result<LoginFlowOutcome> {
    let tier = options
        .google_access_tier
        .unwrap_or(auth::google::GmailAccessTier::Full);
    let services = default_google_services(options);
    let creds = google_login_credentials(options)?;
    let tokens =
        auth::google::login_with_credentials(&creds, &services, tier, options.no_browser).await?;
    let credentials_path = auth::google::tokens_path()?;
    let tokens_path = auth::google::tokens_path()?;

    emit_scriptable_auth_success(
        options.json,
        ScriptableAuthSuccess {
            status: "authenticated",
            provider: provider_id.to_string(),
            account_label: None,
            credentials_path: Some(credentials_path.display().to_string()),
            email: tokens.email.clone(),
        },
    )?;
    if !options.json {
        eprintln!("\nGoogle setup complete!");
        if let Some(email) = tokens.email {
            eprintln!("Account: {}", email);
        }
        eprintln!(
            "Services: {}",
            auth::google::describe_services(&tokens.services, tokens.tier)
        );
        eprintln!("Tokens saved to {}", tokens_path.display());
    }
    crate::telemetry::record_auth_success(provider_id, "oauth");
    Ok(LoginFlowOutcome::Completed)
}

pub(super) async fn complete_scriptable_login(
    provider: LoginProviderDescriptor,
    account_label: Option<&str>,
    options: &LoginOptions,
    input: Option<ProvidedAuthInput>,
) -> Result<LoginFlowOutcome> {
    if account_label.is_some() {
        anyhow::bail!(
            "Do not pass --account when completing a scriptable login. The pending login already stores the target account."
        );
    }

    match provider.target {
        LoginProviderTarget::Claude => {
            complete_scriptable_claude_login(provider.id, options, require_scriptable_input(input)?)
                .await
        }
        LoginProviderTarget::OpenAi if options.complete && input.is_none() => {
            complete_scriptable_openai_device_login(provider.id, options).await
        }
        LoginProviderTarget::OpenAi => {
            complete_scriptable_openai_login(provider.id, options, require_scriptable_input(input)?)
                .await
        }
        LoginProviderTarget::Gemini => {
            complete_scriptable_gemini_login(provider.id, options, require_scriptable_input(input)?)
                .await
        }
        LoginProviderTarget::Antigravity => {
            anyhow::bail!(
                "Antigravity ACP does not support scriptable OAuth completion. Run `jcode login --provider antigravity` or `agy acp --login` interactively."
            )
        }
        LoginProviderTarget::Google => {
            complete_scriptable_google_login(provider.id, options, require_scriptable_input(input)?)
                .await
        }
        LoginProviderTarget::Copilot => {
            if input.is_some() {
                anyhow::bail!(
                    "Copilot completion uses `--complete` and does not accept --callback-url or --auth-code."
                )
            }
            if !options.complete {
                anyhow::bail!("Copilot completion requires `--complete`.")
            }
            complete_scriptable_copilot_login(provider.id, options).await
        }
        LoginProviderTarget::OpenAiCompatible(profile)
            if profile.id == crate::provider_catalog::MUSE_SUBSCRIPTION_PROFILE.id =>
        {
            if input.is_some() {
                anyhow::bail!(
                    "Muse subscription completion uses `--complete` and does not accept --callback-url or --auth-code."
                )
            }
            if !options.complete {
                anyhow::bail!("Muse subscription completion requires `--complete`.")
            }
            complete_scriptable_muse_subscription_login(provider.id, options).await
        }
        _ => anyhow::bail!(
            "Scriptable completion is currently supported for: claude, openai, gemini, google, copilot, muse-subscription."
        ),
    }
}

pub(super) fn cancel_scriptable_login(
    provider: LoginProviderDescriptor,
    options: &LoginOptions,
) -> Result<()> {
    let flow_id = options
        .flow_id
        .as_deref()
        .context("--cancel requires --flow-id.")?;
    let key = match provider.target {
        LoginProviderTarget::Claude => "claude",
        LoginProviderTarget::OpenAi => "openai",
        LoginProviderTarget::Gemini => "gemini",
        LoginProviderTarget::Antigravity => "antigravity",
        LoginProviderTarget::Google => "google",
        LoginProviderTarget::Copilot => "copilot",
        LoginProviderTarget::OpenAiCompatible(profile)
            if profile.id == crate::provider_catalog::MUSE_SUBSCRIPTION_PROFILE.id =>
        {
            "muse-subscription"
        }
        _ => anyhow::bail!("This provider does not support scriptable login cancellation."),
    };
    let path = pending_login_path(key, Some(flow_id))?;
    cancel_scoped_pending_login(&path)?;
    if options.json {
        println!(
            "{}",
            serde_json::json!({
                "status": "cancelled", "provider": provider.id, "flow_id": flow_id
            })
        );
    } else {
        eprintln!("Cancelled pending {} login flow {}.", provider.id, flow_id);
    }
    Ok(())
}

pub(super) fn require_scriptable_input(
    input: Option<ProvidedAuthInput>,
) -> Result<ProvidedAuthInput> {
    input.ok_or_else(|| anyhow::anyhow!("No scriptable auth input was provided."))
}

pub(super) fn resolve_auth_input(value: &str) -> Result<String> {
    if value != "-" {
        return Ok(value.to_string());
    }

    let mut input = String::new();
    std::io::stdin()
        .read_line(&mut input)
        .context("Failed to read auth input from stdin")?;
    let trimmed = input.trim();
    if trimmed.is_empty() {
        anyhow::bail!("No auth input was provided on stdin.");
    }
    Ok(trimmed.to_string())
}

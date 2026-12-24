// Purpose: Run provider login and optionally make the new account the default.
// Invariants: Claude Code login is the default only for a plain interactive Claude login.
// Outbound module/file tree:
// src/cli/dispatch/login_command.rs
// ├── crates/jcode-base/src/auth/account_pool.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/external_auth.rs
// ├── external: anyhow [runtime]
// ├── src/cli/args.rs
// ├── src/cli/login.rs
// ├── src/cli/output.rs
// └── src/cli/provider_init.rs
use anyhow::Result;

use crate::auth;
use crate::cli::args::Command;
use crate::cli::provider_init::ProviderChoice;
use crate::cli::{login, output, provider_init};

/// `jcode login`. `global_provider` and `model` come from the global flags.
pub(super) async fn run_login_command(
    command: Command,
    global_provider: ProviderChoice,
    model: Option<String>,
) -> Result<()> {
    let Command::Login {
        provider: login_provider,
        account,
        make_default,
        enterprise_url,
        no_browser,
        claude_code,
        claude_code_completion,
        oauth,
        print_auth_url,
        callback_url,
        auth_code,
        json,
        complete,
        flow_id,
        cancel,
        no_validate,
        device_code,
        google,
        api_base,
        api_key,
        api_key_env,
        region,
    } = command
    else {
        unreachable!("only the login command reaches here")
    };
    let login_choice = login_provider.unwrap_or(global_provider);
    // Claude Code accounts sign in through the installed CLI by
    // default. Only when that path is valid for this call: Jcode
    // OAuth stays for account labels, --default, browserless and
    // scriptable flows, non-interactive shells, and `--oauth`.
    let claude_code = claude_code
        || (!oauth
            && matches!(login_choice, provider_init::ProviderChoice::Claude)
            && account.is_none()
            && !make_default
            && !no_browser
            && !json
            && !print_auth_url
            && !complete
            && callback_url.is_none()
            && auth_code.is_none()
            && flow_id.is_none()
            && !cancel
            && crate::external_auth::can_prompt_for_external_auth()
            && auth::claude::prefer_claude_code_cli_login());
    let default_family = match &login_choice {
        provider_init::ProviderChoice::Claude => Some("claude"),
        provider_init::ProviderChoice::Openai => Some("openai"),
        _ => None,
    };
    // Checked before the login: afterwards the credentials are already saved.
    let default_before = if make_default {
        let Some(family) = default_family else {
            anyhow::bail!("--default applies to Claude and OpenAI logins only.");
        };
        Some((family, login_account_labels(family)?))
    } else {
        None
    };
    let mut options = login::LoginOptions {
        copilot_enterprise_url: enterprise_url,
        no_browser,
        claude_code,
        claude_code_completion,
        print_auth_url,
        callback_url,
        auth_code,
        json,
        complete,
        flow_id,
        cancel,
        no_validate,
        device_code,
        openai_compatible_api_base: api_base,
        openai_compatible_api_key: api_key,
        openai_compatible_api_key_env: api_key_env,
        openai_compatible_default_model: model,
        region,
        ..Default::default()
    };
    google.apply(&mut options)?;
    login::run_login(&login_choice, account.as_deref(), options).await?;
    if let Some((family, before)) = default_before {
        make_login_default(family, &before, account.as_deref())?;
    }
    Ok(())
}

/// Stored account labels for a provider family, used to find the label a
/// login just created.
fn login_account_labels(family: &str) -> Result<Vec<String>> {
    Ok(match family {
        "claude" => crate::auth::claude::list_accounts()?
            .into_iter()
            .map(|a| a.label)
            .collect(),
        _ => crate::auth::codex::list_accounts()?
            .into_iter()
            .map(|a| a.label)
            .collect(),
    })
}

/// `jcode login --default`: make the account just logged in the default for
/// new windows. Existing pinned windows keep their account.
fn make_login_default(family: &str, before: &[String], requested: Option<&str>) -> Result<()> {
    let after = login_account_labels(family)?;
    let label = after
        .iter()
        .find(|label| !before.contains(label))
        .cloned()
        .or_else(|| {
            requested
                .filter(|r| after.iter().any(|l| l == r))
                .map(str::to_string)
        })
        .or_else(|| match family {
            "claude" => crate::auth::claude::active_account_label(),
            _ => crate::auth::codex::active_account_label(),
        });
    let Some(label) = label else {
        anyhow::bail!("No saved account to make the default.");
    };
    match family {
        "claude" => crate::auth::claude::set_active_account(&label)?,
        _ => crate::auth::codex::set_active_account(&label)?,
    }
    let route = if family == "claude" {
        "claude-oauth"
    } else {
        "openai-oauth"
    };
    let _ = crate::auth::account_pool::sync_order_with_default_route(route);
    output::stderr_info(format!(
        "{label} is now the default account for new windows."
    ));
    Ok(())
}

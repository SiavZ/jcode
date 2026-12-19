// Purpose: Map aliases, masked tags and rename operands to concrete account targets.
// Invariants: Resolve a masked address only when exactly one account matches and use remote inventory for remote targets.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/auth_account_commands/targets.rs
// ├── crates/jcode-base/src/auth/account_pool.rs
// ├── crates/jcode-base/src/auth/account_store.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-base/src/usage/remote_accounts.rs
// ├── crates/jcode-provider-core/src/lib.rs
// └── crates/jcode-tui/src/tui/app/auth_types.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/auth_account_commands/targets.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_commands.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_commands/diagnostics.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_commands/parser.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_commands/ssh.rs
// └── crates/jcode-tui/src/tui/app/auth_account_picker/account_center.rs
use super::*;

pub(crate) fn account_targets(remote: bool) -> Vec<crate::auth::account_pool::OAuthLogin> {
    if !remote {
        return crate::auth::account_pool::oauth_logins();
    }
    let Some((claude, openai)) = crate::usage::remote_account_list() else {
        return Vec::new();
    };
    [("claude", claude), ("openai", openai)]
        .into_iter()
        .flat_map(|(provider, accounts)| {
            accounts
                .into_iter()
                .map(move |account| crate::auth::account_pool::OAuthLogin {
                    provider,
                    label: account.label,
                    email: account.email,
                    active: false,
                })
        })
        .collect()
}

fn unique_target<'a>(
    accounts: &'a [crate::auth::account_pool::OAuthLogin],
    provider: Option<&str>,
    tag: &str,
) -> Option<&'a crate::auth::account_pool::OAuthLogin> {
    let mut matches = accounts.iter().filter(|account| {
        provider.is_none_or(|id| id == account.provider)
            && crate::auth::account_store::masked_account_name(account.email.as_deref()) == tag
    });
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

// Resolve typed tags only. Picker actions carry the original, unambiguous key.
pub(super) fn resolve_masked_target(
    mut command: AccountCommand,
    remote: bool,
) -> Result<AccountCommand, String> {
    let (provider, label) = match &mut command {
        AccountCommand::UseInWindow { provider_id, label }
        | AccountCommand::Remove { provider_id, label }
        | AccountCommand::Add {
            provider_id,
            label: Some(label),
        } => (Some(provider_id.as_str()), label),
        _ => return Ok(command),
    };
    if !label.contains("*@") && !label.contains("***") {
        return Ok(command);
    }
    let (tag, suffix) = label
        .strip_suffix(" confirm")
        .map_or((label.as_str(), ""), |tag| (tag, " confirm"));
    let accounts = account_targets(remote);
    let target = unique_target(&accounts, provider, tag).ok_or_else(|| {
        "No unique account matches that masked email. Select the login in /account instead."
            .to_string()
    })?;
    if provider.is_none() {
        return Ok(AccountCommand::UseInWindow {
            provider_id: target.provider.into(),
            label: target.label.clone(),
        });
    }
    *label = format!("{}{suffix}", target.label);
    Ok(command)
}

pub(super) fn split_account_rename_target(
    value: &str,
    provider_id: Option<&str>,
) -> (String, Option<String>) {
    let mut labels = Vec::new();
    if provider_id.is_none_or(|provider| matches!(provider, "claude" | "anthropic")) {
        labels.extend(
            crate::auth::claude::list_accounts()
                .unwrap_or_default()
                .into_iter()
                .map(|a| a.label),
        );
    }
    if provider_id.is_none_or(|provider| provider == "openai") {
        labels.extend(
            crate::auth::codex::list_accounts()
                .unwrap_or_default()
                .into_iter()
                .map(|a| a.label),
        );
    }
    // Prefer the longest saved name, so a login named "work account" is not
    // mistaken for a login named "work" followed by a new name.
    labels.sort_by_key(|label| std::cmp::Reverse(label.len()));
    for label in labels {
        if value == label {
            return (label, None);
        }
        if let Some(rest) = value.strip_prefix(&label)
            && rest.chars().next().is_some_and(char::is_whitespace)
        {
            return (label, Some(rest.trim().to_string()));
        }
    }
    value.split_once(char::is_whitespace).map_or_else(
        || (value.to_string(), None),
        |(label, name)| (label.to_string(), Some(name.trim().to_string())),
    )
}

/// Provider family for a stored label: the label prefix first, then the
/// stored account lists (labels and emails), so `/accounts fox@example.com`
/// and custom labels still work.
pub(crate) fn infer_account_provider(label: &str) -> Result<(String, String), String> {
    if let Some(kind) = jcode_provider_core::AccountProviderKind::from_label(label) {
        return Ok((kind.key().to_string(), label.to_string()));
    }
    let claude = crate::auth::claude::list_accounts()
        .unwrap_or_default()
        .into_iter()
        .find(|account| account.label == label || account.email.as_deref() == Some(label))
        .map(|account| account.label);
    let openai = crate::auth::codex::list_accounts()
        .unwrap_or_default()
        .into_iter()
        .find(|account| account.label == label || account.email.as_deref() == Some(label))
        .map(|account| account.label);
    match (claude, openai) {
        (Some(found), None) => Ok(("claude".to_string(), found)),
        (None, Some(found)) => Ok(("openai".to_string(), found)),
        (Some(_), Some(_)) => Err(format!(
            "{label} matches both a Claude and an OpenAI account. Use /accounts claude switch {label} or /accounts openai switch {label}."
        )),
        (None, None) => Err(format!(
            "No Claude or OpenAI account named {label}. Use /accounts to list saved accounts."
        )),
    }
}

pub(super) fn use_in_window_for_label(label: &str) -> Result<AccountCommand, String> {
    infer_account_provider(label.trim())
        .map(|(provider_id, label)| AccountCommand::UseInWindow { provider_id, label })
}

pub(super) fn set_default_for_label(label: &str) -> Result<AccountCommand, String> {
    infer_account_provider(label.trim())
        .map(|(provider_id, label)| AccountCommand::SetDefault { provider_id, label })
}

pub(crate) fn resolve_account_provider_descriptor(
    input: &str,
) -> Option<crate::provider_catalog::LoginProviderDescriptor> {
    crate::provider_catalog::resolve_login_provider(input)
}

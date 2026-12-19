// Purpose: Replace a verified login, rename an account or upsert a saved Claude record.
// Invariants: Reject identity collisions before mutation and coordinate renamed labels with pool and transport settings.
// Outbound module/file tree:
// crates/jcode-base/src/auth/claude_replacement.rs
// ├── crates/jcode-base/src/auth/account_pool.rs
// ├── crates/jcode-base/src/auth/account_store.rs
// ├── crates/jcode-base/src/auth/account_store/labels.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/claude/accounts.rs
// ├── crates/jcode-base/src/config.rs
// ├── external: anyhow [runtime]
// └── external: uuid [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/claude_replacement.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/claude_cli_completion_tests.rs
// ├── crates/jcode-base/src/auth/claude_external_selection_tests.rs
// ├── crates/jcode-base/src/auth/claude_publication_tests.rs
// ├── crates/jcode-base/src/auth/claude_refresh_transaction_part_1_tests.rs
// ├── crates/jcode-base/src/auth/claude_refresh_transaction_tests.rs
// ├── crates/jcode-base/src/auth/claude_replacement_tests.rs
// ├── crates/jcode-base/src/auth/claude_saved_grants_tests.rs
// ├── crates/jcode-base/src/auth/claude_shared_grant_tests.rs
// ├── crates/jcode-base/src/auth/claude_source_store_tests.rs
// ├── crates/jcode-base/src/auth/claude_tests.rs
// ├── crates/jcode-base/src/auth/claude_validation_refresh_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01.rs
// └── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01/account_actions.rs
use super::{AnthropicAccount, JcodeAuthFile, account_identity, load_auth_file, save_auth_file};
use anyhow::Result;

/// Replace exactly one existing saved login, without adding a label or moving defaults.
pub fn replace_account_if_unchanged(
    label: &str,
    expected_identity: Option<&str>,
    replacement: AnthropicAccount,
) -> Result<()> {
    let _store_lock = crate::auth::account_store::lock_home_store("auth.json")?;
    let mut auth = load_auth_file()?;
    replace_saved_login(&mut auth, label, expected_identity, replacement)?;
    save_auth_file(&auth)
}

pub(super) fn replace_saved_login(
    auth: &mut JcodeAuthFile,
    label: &str,
    expected_identity: Option<&str>,
    mut replacement: AnthropicAccount,
) -> Result<()> {
    let index = auth
        .anthropic_accounts
        .iter()
        .position(|a| a.label == label)
        .ok_or_else(|| {
            anyhow::anyhow!("The saved login was removed or renamed. No credentials were replaced.")
        })?;
    if account_identity(&auth.anthropic_accounts[index]).as_deref() != expected_identity {
        anyhow::bail!(
            "The saved login changed while authentication was pending. No credentials were replaced."
        );
    }
    let email = replacement
        .email
        .as_deref()
        .map(str::trim)
        .filter(|email| !email.is_empty())
        .ok_or_else(|| {
            anyhow::anyhow!(
                "Could not verify the replacement login identity. No credentials were replaced."
            )
        })?;
    if auth.anthropic_accounts.iter().enumerate().any(|(i, a)| {
        i != index
            && a.email
                .as_deref()
                .is_some_and(|existing| existing.trim().eq_ignore_ascii_case(email))
    }) {
        anyhow::bail!(
            "This identity is already saved under another account. Use that saved login instead. No credentials were replaced."
        );
    }
    replacement.label = label.to_string();
    replacement.record_id = Some(uuid::Uuid::new_v4().to_string());
    auth.anthropic_accounts[index] = replacement;
    Ok(())
}

/// Rename an account's label. The label is the human-facing name shown in the
/// picker, so this is the account "rename". References to the old label (the
/// active account and the runtime override) are migrated. Identity-based session
/// pins continue resolving to the renamed login.
pub fn rename_account(old_label: &str, new_label: &str) -> Result<()> {
    let new_label = new_label.trim();
    if new_label.is_empty() {
        anyhow::bail!("New account name cannot be empty");
    }
    if matches!(new_label, "default" | "main")
        || new_label
            .strip_prefix("claude-")
            .is_some_and(|suffix| !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit()))
    {
        anyhow::bail!("That name is reserved for legacy account migration; choose a custom name");
    }
    let _store_lock = crate::auth::account_store::lock_home_store("auth.json")?;
    let mut auth = load_auth_file()?;
    if new_label == old_label {
        if auth
            .anthropic_accounts
            .iter()
            .any(|account| account.label == old_label)
        {
            return Ok(());
        }
        anyhow::bail!("No account with label '{}' found", old_label);
    }
    if auth.anthropic_accounts.iter().any(|a| a.label == new_label) {
        anyhow::bail!("An account named '{}' already exists", new_label);
    }
    let Some(account) = auth
        .anthropic_accounts
        .iter_mut()
        .find(|a| a.label == old_label)
    else {
        anyhow::bail!("No account with label '{}' found", old_label);
    };
    account.label = new_label.to_string();

    if auth.active_anthropic_account.as_deref() == Some(old_label) {
        auth.active_anthropic_account = Some(new_label.to_string());
    }

    crate::auth::account_pool::save_renamed_account("claude", old_label, new_label, || {
        save_auth_file(&auth)
    })?;

    if super::get_active_account_override().as_deref() == Some(old_label) {
        super::set_active_account_override(Some(new_label.to_string()));
    }
    if crate::config::config()
        .provider
        .claude_code
        .uses_native(old_label)
    {
        crate::config::Config::set_claude_account_native(old_label, false, Some(new_label))?;
    }

    Ok(())
}

/// Add or update an account. Returns the label used.
pub fn upsert_account(mut account: AnthropicAccount) -> Result<String> {
    let _store_lock = crate::auth::account_store::lock_home_store("auth.json")?;
    let mut auth = load_auth_file()?;
    account.record_id = auth
        .anthropic_accounts
        .iter()
        .find(|stored| {
            stored.label == account.label
                && ((!account.refresh.is_empty() && stored.refresh == account.refresh)
                    || (account.refresh.is_empty()
                        && !account.access.is_empty()
                        && stored.access == account.access))
        })
        .and_then(|stored| stored.record_id.clone())
        .or_else(|| Some(uuid::Uuid::new_v4().to_string()));
    if let Some(id) = &account.record_id {
        auth.retired_grants.insert(id.clone());
    }
    let label = crate::auth::account_store::upsert_account(
        super::ACCOUNT_LABEL_PREFIX,
        &mut auth.anthropic_accounts,
        &mut auth.active_anthropic_account,
        account,
        |account| account.label.as_str(),
        |account, label| account.label = label,
    );
    save_auth_file(&auth)?;
    Ok(label)
}

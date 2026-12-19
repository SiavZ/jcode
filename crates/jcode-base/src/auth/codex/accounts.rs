// Purpose: List, rename, replace, switch and update saved OpenAI accounts under the shared writer lock.
// Invariants: Preserve matching record IDs and reject unverifiable or duplicate workspace replacements.
// Outbound module/file tree:
// crates/jcode-base/src/auth/codex/accounts.rs
// ├── crates/jcode-base/src/auth/account_pool.rs
// ├── crates/jcode-base/src/auth/account_store/labels.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/status_cache/invalidation.rs
// ├── crates/jcode-base/src/config.rs
// ├── external: anyhow [runtime]
// └── external: uuid [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/codex/accounts.rs
// ├── crates/jcode-base/src/auth/claude_source_store_tests.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/codex_refresh_cas_tests.rs
// ├── crates/jcode-base/src/auth/codex_replacement_tests.rs
// ├── crates/jcode-base/src/auth/codex_tests.rs
// ├── crates/jcode-tui/src/tui/app/model_context.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01/account_actions.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01/account_overview.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01/account_routing.rs
// ├── crates/jcode-tui/src/tui/app/usage_reset_quota.rs
// ├── crates/jcode-tui/src/tui/app/window_account.rs
// └── crates/jcode-tui/src/tui/app/window_account/local.rs
use super::*;

pub fn list_accounts() -> Result<Vec<OpenAiAccount>> {
    let mut auth = load_auth_file()?;
    // Older saved logins may only have email metadata in the ID token.
    for account in &mut auth.openai_accounts {
        if account
            .email
            .as_deref()
            .is_none_or(|email| email.trim().is_empty())
        {
            account.email = account.id_token.as_deref().and_then(extract_email);
        }
    }
    Ok(auth.openai_accounts)
}

/// Label of the saved account whose tokens these credentials are. This is the
/// account a request actually authenticates as, which can differ from the
/// globally active login when a session loaded its credentials earlier.
pub fn account_label_for_credentials(
    accounts: &[OpenAiAccount],
    credentials: &CodexCredentials,
) -> Option<String> {
    accounts
        .iter()
        .find(|account| {
            (!credentials.access_token.is_empty()
                && account.access_token == credentials.access_token)
                || (!credentials.refresh_token.is_empty()
                    && account.refresh_token == credentials.refresh_token)
        })
        .or_else(|| {
            // Tokens rotate; the ChatGPT account id is stable per login.
            let account_id = credentials.account_id.as_deref()?;
            let mut matches = accounts
                .iter()
                .filter(|account| account.account_id.as_deref() == Some(account_id));
            let account = matches.next()?;
            matches.next().is_none().then_some(account)
        })
        .map(|account| account.label.clone())
}

pub fn active_account_label() -> Option<String> {
    let auth = load_auth_file().ok()?;
    crate::auth::account_store::active_account_label(
        get_active_account_override(),
        auth.active_openai_account,
        &auth.openai_accounts,
        |account| account.label.as_str(),
    )
}

pub fn set_active_account(label: &str) -> Result<()> {
    set_default_account(label)?;
    set_active_account_override(Some(label.to_string()));
    Ok(())
}

/// Persist the stored default account without setting the runtime override.
pub fn set_default_account(label: &str) -> Result<()> {
    let _lock = lock_auth_file()?;
    let mut auth = load_auth_file_unlocked()?;
    crate::auth::account_store::set_active_account(
        label,
        &auth.openai_accounts,
        &mut auth.active_openai_account,
        "No OpenAI account with label '{}' found",
        |account| account.label.as_str(),
    )?;
    save_auth_file_unlocked(&auth)
}

pub fn upsert_account(account: OpenAiAccount) -> Result<String> {
    let _lock = lock_auth_file()?;
    upsert_account_unlocked(account)
}

fn upsert_account_unlocked(mut account: OpenAiAccount) -> Result<String> {
    let mut auth = load_auth_file_unlocked()?;
    account.record_id = auth
        .openai_accounts
        .iter()
        .find(|stored| {
            stored.label == account.label
                && ((!account.refresh_token.is_empty()
                    && stored.refresh_token == account.refresh_token)
                    || (account.refresh_token.is_empty()
                        && !account.access_token.is_empty()
                        && stored.access_token == account.access_token))
        })
        .and_then(|stored| stored.record_id.clone())
        .or_else(|| Some(uuid::Uuid::new_v4().to_string()));
    let label = crate::auth::account_store::upsert_account(
        ACCOUNT_LABEL_PREFIX,
        &mut auth.openai_accounts,
        &mut auth.active_openai_account,
        account,
        |account| account.label.as_str(),
        |account, label| account.label = label,
    );
    save_auth_file_unlocked(&auth)?;
    Ok(label)
}

pub fn remove_account(label: &str) -> Result<()> {
    let _lock = lock_auth_file()?;
    let mut auth = load_auth_file_unlocked()?;
    let before = auth.openai_accounts.len();
    auth.openai_accounts
        .retain(|account| account.label != label);
    if auth.openai_accounts.len() == before {
        anyhow::bail!("No OpenAI account with label '{}' found", label);
    }

    if auth.active_openai_account.as_deref() == Some(label) {
        auth.active_openai_account = auth.openai_accounts.first().map(|a| a.label.clone());
    }

    save_auth_file_unlocked(&auth)?;

    if get_active_account_override().as_deref() == Some(label) {
        set_active_account_override(auth.active_openai_account.clone());
    }

    Ok(())
}

/// Rename an account's label (the human-facing name shown in the picker).
/// References to the old label (active account and runtime override) are
/// migrated; identity-based session pins continue resolving to the renamed login.
pub fn rename_account(old_label: &str, new_label: &str) -> Result<()> {
    let _lock = lock_auth_file()?;
    let new_label = new_label.trim();
    if new_label.is_empty() {
        anyhow::bail!("New account name cannot be empty");
    }
    if matches!(new_label, "default" | "main")
        || new_label
            .strip_prefix("openai-")
            .is_some_and(|suffix| !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit()))
    {
        anyhow::bail!("That name is reserved for legacy account migration; choose a custom name");
    }
    let mut auth = load_auth_file_unlocked()?;
    if new_label == old_label {
        if auth
            .openai_accounts
            .iter()
            .any(|account| account.label == old_label)
        {
            return Ok(());
        }
        anyhow::bail!("No OpenAI account with label '{}' found", old_label);
    }
    if auth.openai_accounts.iter().any(|a| a.label == new_label) {
        anyhow::bail!("An account named '{}' already exists", new_label);
    }
    let Some(account) = auth
        .openai_accounts
        .iter_mut()
        .find(|a| a.label == old_label)
    else {
        anyhow::bail!("No OpenAI account with label '{}' found", old_label);
    };
    account.label = new_label.to_string();

    if auth.active_openai_account.as_deref() == Some(old_label) {
        auth.active_openai_account = Some(new_label.to_string());
    }

    crate::auth::account_pool::save_renamed_account("openai", old_label, new_label, || {
        save_auth_file_unlocked(&auth)
    })?;

    if get_active_account_override().as_deref() == Some(old_label) {
        set_active_account_override(Some(new_label.to_string()));
    }

    Ok(())
}

pub fn clear_accounts() -> Result<usize> {
    let _lock = lock_auth_file()?;
    let mut auth = load_auth_file_unlocked()?;
    let removed = auth.openai_accounts.len();
    auth.openai_accounts.clear();
    auth.active_openai_account = None;
    save_auth_file_unlocked(&auth)?;
    set_active_account_override(None);
    Ok(removed)
}

pub fn update_account_tokens(
    label: &str,
    access_token: &str,
    refresh_token: &str,
    id_token: Option<String>,
    account_id: Option<String>,
    expires_at: Option<i64>,
) -> Result<()> {
    let _lock = lock_auth_file()?;
    let mut auth = load_auth_file_unlocked()?;
    if let Some(account) = auth
        .openai_accounts
        .iter_mut()
        .find(|account| account.label == label)
    {
        account.access_token = access_token.to_string();
        account.refresh_token = refresh_token.to_string();
        // Refresh grants may omit id_token. Keep identity hints from login so
        // cloud return can still verify the same account after token rotation.
        if let Some(email) = id_token.as_deref().and_then(extract_email) {
            account.email = Some(email);
        }
        if let Some(identity) =
            account_id.or_else(|| id_token.as_deref().and_then(extract_account_id))
        {
            account.account_id = Some(identity);
        }
        if id_token.is_some() {
            account.id_token = id_token;
        }
        account.expires_at = expires_at;
        save_auth_file_unlocked(&auth)?;
        Ok(())
    } else {
        anyhow::bail!(
            "No OpenAI account with label '{}' found for token update",
            label
        );
    }
}

/// Replace exactly one existing saved login, without adding a label or moving defaults.
pub fn replace_account_if_unchanged(
    label: &str,
    expected_identity: Option<&str>,
    replacement: OpenAiAccount,
) -> Result<()> {
    let _lock = lock_auth_file()?;
    let mut auth = load_auth_file_unlocked()?;
    replace_saved_login(&mut auth, label, expected_identity, replacement)?;
    save_auth_file_unlocked(&auth)
}

pub(super) fn replace_saved_login(
    auth: &mut JcodeOpenAiAuthFile,
    label: &str,
    expected_identity: Option<&str>,
    mut replacement: OpenAiAccount,
) -> Result<()> {
    let index = auth
        .openai_accounts
        .iter()
        .position(|a| a.label == label)
        .ok_or_else(|| {
            anyhow::anyhow!("The saved login was removed or renamed. No credentials were replaced.")
        })?;
    if account_identity(&auth.openai_accounts[index]).as_deref() != expected_identity {
        anyhow::bail!(
            "The saved login changed while authentication was pending. No credentials were replaced."
        );
    }
    // Only claims from the new login establish its identity, never old metadata
    // or the refresh-token fingerprint used as a last-resort session pin.
    let identity = account_identity(&replacement)
        .filter(|id| !id.starts_with("rt:"))
        .ok_or_else(|| {
            anyhow::anyhow!(
                "Could not verify the replacement login identity. No credentials were replaced."
            )
        })?;
    if auth
        .openai_accounts
        .iter()
        .enumerate()
        .any(|(i, a)| i != index && account_identity(a).as_deref() == Some(identity.as_str()))
    {
        anyhow::bail!(
            "This identity is already saved under another account. Use that saved login instead. No credentials were replaced."
        );
    }
    replacement.label = label.to_string();
    replacement.record_id = Some(uuid::Uuid::new_v4().to_string());
    auth.openai_accounts[index] = replacement;
    Ok(())
}

pub fn update_account_profile(label: &str, email: Option<String>) -> Result<()> {
    let _lock = lock_auth_file()?;
    let mut auth = load_auth_file_unlocked()?;
    if let Some(account) = auth
        .openai_accounts
        .iter_mut()
        .find(|account| account.label == label)
    {
        account.email = email;
        save_auth_file_unlocked(&auth)?;
        Ok(())
    } else {
        anyhow::bail!(
            "No OpenAI account with label '{}' found for profile update",
            label
        );
    }
}

pub fn upsert_account_from_tokens(
    label: &str,
    access_token: &str,
    refresh_token: &str,
    id_token: Option<String>,
    expires_at: Option<i64>,
) -> Result<String> {
    let _lock = lock_auth_file()?;
    let creds = CodexCredentials {
        access_token: access_token.to_string(),
        refresh_token: refresh_token.to_string(),
        account_id: id_token.as_deref().and_then(extract_account_id),
        id_token,
        expires_at,
    };
    let email = creds.id_token.as_deref().and_then(extract_email);
    let mut account = account_from_credentials(label, &creds, email);
    // A refresh response without an id_token must not erase the identity
    // (email/account id) that per-session account pins resolve against.
    if let Some(existing) = load_auth_file_unlocked()
        .ok()
        .and_then(|auth| auth.openai_accounts.into_iter().find(|a| a.label == label))
    {
        if account.email.is_none() {
            account.email = existing.email;
        }
        if account.account_id.is_none() {
            account.account_id = existing.account_id;
        }
    }
    upsert_account_unlocked(account)
}

pub fn trust_legacy_auth_for_future_use() -> Result<()> {
    crate::config::Config::allow_external_auth_source_for_path(
        LEGACY_CODEX_AUTH_SOURCE_ID,
        &legacy_auth_path()?,
    )?;
    crate::auth::AuthStatus::invalidate_cache();
    Ok(())
}

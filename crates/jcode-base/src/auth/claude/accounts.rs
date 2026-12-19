// Purpose: Migrate saved Anthropic accounts, maintain selection and profiles, and apply matching refreshes to account rows.
// Invariants: Keep record IDs stable across label changes and require one matching initiator before changing any shared grant.
// Outbound module/file tree:
// crates/jcode-base/src/auth/claude/accounts.rs
// ├── crates/jcode-base/src/auth/account_store.rs
// ├── crates/jcode-base/src/auth/account_store/labels.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/claude_source_store.rs
// ├── crates/jcode-base/src/auth/oauth/types.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/usage/credential_keys.rs
// ├── external: anyhow [runtime]
// ├── external: jcode_provider_core [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: uuid [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/claude/accounts.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/claude_cli_completion.rs
// ├── crates/jcode-base/src/auth/claude_cli_completion/validation.rs
// ├── crates/jcode-base/src/auth/claude_cli_completion_tests.rs
// ├── crates/jcode-base/src/auth/claude_code.rs
// ├── crates/jcode-base/src/auth/claude_code/access.rs
// ├── crates/jcode-base/src/auth/claude_credential_source.rs
// ├── crates/jcode-base/src/auth/claude_external_binding.rs
// ├── crates/jcode-base/src/auth/claude_external_refresh.rs
// ├── crates/jcode-base/src/auth/claude_external_refresh_part_1_tests.rs
// ├── crates/jcode-base/src/auth/claude_external_refresh_tests.rs
// ├── crates/jcode-base/src/auth/claude_external_selection_tests.rs
// ├── crates/jcode-base/src/auth/claude_grant_store_tests.rs
// ├── crates/jcode-base/src/auth/claude_intermediate_grant_tests.rs
// ├── crates/jcode-base/src/auth/claude_native_selection.rs
// ├── crates/jcode-base/src/auth/claude_publication_tests.rs
// ├── crates/jcode-base/src/auth/claude_refresh_cas.rs
// ├── crates/jcode-base/src/auth/claude_refresh_transaction_part_1_tests.rs
// ├── crates/jcode-base/src/auth/claude_refresh_transaction_tests.rs
// ├── crates/jcode-base/src/auth/claude_refresh_transaction_tests/aliases.rs
// ├── crates/jcode-base/src/auth/claude_replacement.rs
// ├── crates/jcode-base/src/auth/claude_replacement_tests.rs
// ├── crates/jcode-base/src/auth/claude_saved_grants.rs
// ├── crates/jcode-base/src/auth/claude_saved_grants_tests.rs
// ├── crates/jcode-base/src/auth/claude_shared_grant_tests.rs
// ├── crates/jcode-base/src/auth/claude_shared_grant_tests/admission.rs
// ├── crates/jcode-base/src/auth/claude_source_store_tests.rs
// ├── crates/jcode-base/src/auth/claude_standalone_usage_tests.rs
// ├── crates/jcode-base/src/auth/claude_tests.rs
// ├── crates/jcode-base/src/auth/claude_tests/external.rs
// ├── crates/jcode-base/src/auth/claude_usage_rotation_tests.rs
// ├── crates/jcode-base/src/auth/claude_validation_refresh_tests.rs
// ├── crates/jcode-tui/src/tui/app/model_context.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01/account_overview.rs
// ├── crates/jcode-tui/src/tui/app/usage_reset.rs
// ├── crates/jcode-tui/src/tui/app/window_account.rs
// └── crates/jcode-tui/src/tui/app/window_account/local.rs
use super::*;

/// Set the runtime override for the active account label.
/// This allows `/accounts switch <label>` to take effect without rewriting the file.
pub fn set_active_account_override(label: Option<String>) {
    if get_active_account_override() != label {
        crate::usage::observe_selected_key(None);
    }
    crate::auth::account_store::set_runtime_active_override(ACCOUNT_LABEL_PREFIX, label);
}

pub fn get_active_account_override() -> Option<String> {
    crate::auth::account_store::runtime_active_override(ACCOUNT_LABEL_PREFIX)
}

pub fn primary_account_label() -> String {
    crate::auth::account_store::canonical_account_label(ACCOUNT_LABEL_PREFIX, 1)
}

pub fn next_account_label() -> Result<String> {
    let auth = load_auth_file()?;
    Ok(crate::auth::account_store::next_account_label(
        ACCOUNT_LABEL_PREFIX,
        auth.anthropic_accounts
            .iter()
            .map(|account| account.label.as_str()),
    ))
}

pub fn login_target_label(requested: Option<&str>) -> Result<String> {
    let auth = load_auth_file()?;
    Ok(crate::auth::account_store::login_target_label(
        ACCOUNT_LABEL_PREFIX,
        requested,
        auth.active_anthropic_account,
        &auth.anthropic_accounts,
        |account| account.label.as_str(),
    ))
}

fn relabel_accounts(auth: &mut JcodeAuthFile) -> bool {
    let outcome = crate::auth::account_store::relabel_accounts(
        ACCOUNT_LABEL_PREFIX,
        &mut auth.anthropic_accounts,
        &mut auth.active_anthropic_account,
        get_active_account_override(),
        |account| account.label.as_str(),
        |account, label| account.label = label,
    );
    if let Some(label) = outcome.canonical_override_label {
        set_active_account_override(Some(label));
    }
    outcome.changed
}

// ---- Multi-account helpers ----

/// Read the jcode auth file, auto-migrating from legacy format if needed.
pub fn load_auth_file() -> Result<JcodeAuthFile> {
    let _store_lock = crate::auth::account_store::lock_home_store("auth.json")?;
    let path = jcode_path()?;
    if !path.exists() {
        crate::usage::update_anthropic_usage_credentials(std::iter::empty());
        return Ok(JcodeAuthFile::default());
    }

    crate::storage::harden_secret_file_permissions(&path);

    let mut auth: JcodeAuthFile = crate::storage::read_json::<serde_json::Value>(&path)
        .and_then(|value| {
            let bindings = source_store::bindings(&value)?;
            let mut auth: JcodeAuthFile = serde_json::from_value(value.clone())?;
            auth.source_bindings = bindings;
            auth.saved_grants = source_store::read(&value, &crate::storage::jcode_dir()?)?;
            Ok(auth)
        })
        .inspect_err(|_| crate::usage::update_anthropic_usage_credentials(std::iter::empty()))
        .with_context(|| format!("Could not read jcode credentials from {:?}", path))?;

    if auth.anthropic_accounts.is_empty()
        && let Some(legacy) = auth.anthropic.take()
        && !legacy.access.is_empty()
    {
        crate::logging::info("Migrating legacy single-account auth.json to multi-account format");
        auth.anthropic_accounts.push(AnthropicAccount {
            record_id: None,
            label: primary_account_label(),
            access: legacy.access,
            refresh: legacy.refresh,
            expires: legacy.expires,
            email: None,
            subscription_type: Some("max".to_string()),
            scopes: Vec::new(),
        });
        auth.active_anthropic_account = Some(primary_account_label());
        let _ = save_auth_file(&auth);
    }

    let mut migrated = false;
    for account in &mut auth.anthropic_accounts {
        if account.record_id.is_none() {
            account.record_id = Some(uuid::Uuid::new_v4().to_string());
            migrated = true;
        }
    }
    let relabeled = relabel_accounts(&mut auth);
    if migrated || relabeled {
        crate::logging::info(
            "Renaming Claude accounts to animal labels (claude-otter, claude-fox, ...)",
        );
        save_auth_file(&auth)?;
    }

    if auth.saved_grants.is_none() {
        save_auth_file(&auth)?;
        let value: serde_json::Value = crate::storage::read_json(&path)?;
        auth.saved_grants = source_store::read(&value, &crate::storage::jcode_dir()?)?;
    }
    crate::usage::update_anthropic_usage_credentials_with_active(
        auth.anthropic_accounts
            .iter()
            .map(|account| (account.label.as_str(), account.access.as_str())),
        auth.active_anthropic_account.clone(),
    );
    Ok(auth)
}

/// Write the jcode auth file (multi-account format).
pub fn save_auth_file(auth: &JcodeAuthFile) -> Result<()> {
    source_store::save(auth, &Bindings::new())
}

/// List all configured Anthropic accounts.
pub fn list_accounts() -> Result<Vec<AnthropicAccount>> {
    let auth = load_auth_file()?;
    Ok(auth.anthropic_accounts)
}

/// Get the label of the currently active account (runtime override > file > first account).
pub fn active_account_label() -> Option<String> {
    let auth = load_auth_file().ok()?;
    crate::auth::account_store::active_account_label(
        get_active_account_override(),
        auth.active_anthropic_account,
        &auth.anthropic_accounts,
        |account| account.label.as_str(),
    )
}

/// Persist the active account choice to disk (and set the runtime override).
pub fn set_active_account(label: &str) -> Result<()> {
    set_default_account(label)?;
    set_active_account_override(Some(label.to_string()));
    Ok(())
}

/// Persist the stored default account without setting the runtime override.
pub fn set_default_account(label: &str) -> Result<()> {
    let _store_lock = crate::auth::account_store::lock_home_store("auth.json")?;
    let mut auth = load_auth_file()?;
    crate::auth::account_store::set_active_account(
        label,
        &auth.anthropic_accounts,
        &mut auth.active_anthropic_account,
        "No account with label '{}' found",
        |account| account.label.as_str(),
    )?;
    save_auth_file(&auth)
}

/// Remove an account by label.
pub fn remove_account(label: &str) -> Result<()> {
    let _store_lock = crate::auth::account_store::lock_home_store("auth.json")?;
    let mut auth = load_auth_file()?;
    let before = auth.anthropic_accounts.len();
    auth.anthropic_accounts.retain(|a| a.label != label);
    if auth.anthropic_accounts.len() == before {
        anyhow::bail!("No account with label '{}' found", label);
    }

    if auth.active_anthropic_account.as_deref() == Some(label) {
        auth.active_anthropic_account = auth.anthropic_accounts.first().map(|a| a.label.clone());
    }

    save_auth_file(&auth)?;

    if get_active_account_override().as_deref() == Some(label) {
        set_active_account_override(auth.active_anthropic_account.clone());
    }
    if crate::config::config()
        .provider
        .claude_code
        .uses_native(label)
    {
        crate::config::Config::set_claude_account_native(label, false, None)?;
    }

    Ok(())
}

/// Remove every stored Anthropic account in one write.
pub fn clear_accounts() -> Result<usize> {
    let _store_lock = crate::auth::account_store::lock_home_store("auth.json")?;
    let mut auth = load_auth_file()?;
    let removed = auth.anthropic_accounts.len();
    auth.anthropic_accounts.clear();
    auth.active_anthropic_account = None;
    save_auth_file(&auth)?;
    set_active_account_override(None);
    Ok(removed)
}

/// Update tokens for a specific account (called after token refresh).
pub fn update_account_tokens(label: &str, access: &str, refresh: &str, expires: i64) -> Result<()> {
    let _store_lock = crate::auth::account_store::lock_home_store("auth.json")?;
    let mut auth = load_auth_file()?;
    if let Some(account) = auth
        .anthropic_accounts
        .iter_mut()
        .find(|a| a.label == label)
    {
        if let Some(id) = &account.record_id {
            auth.retired_grants.insert(id.clone());
        }
        account.access = access.to_string();
        account.refresh = refresh.to_string();
        account.expires = expires;
        save_auth_file(&auth)?;
        Ok(())
    } else {
        anyhow::bail!("No account with label '{}' found for token update", label);
    }
}

/// Update profile metadata for a specific account.
pub fn update_account_profile(label: &str, email: Option<String>) -> Result<()> {
    update_account_profile_metadata(label, email, None)
}

/// Merge discovered profile fields in one locked write, preserving credentials
/// and last-known metadata when the profile endpoint omits a field.
pub fn update_account_profile_metadata(
    label: &str,
    email: Option<String>,
    subscription_type: Option<String>,
) -> Result<()> {
    let _store_lock = crate::auth::account_store::lock_home_store("auth.json")?;
    let mut auth = load_auth_file()?;
    if let Some(account) = auth
        .anthropic_accounts
        .iter_mut()
        .find(|a| a.label == label)
    {
        if let Some(email) = email.filter(|value| !value.trim().is_empty()) {
            account.email = Some(email);
        }
        if let Some(subscription_type) = subscription_type.filter(|value| !value.trim().is_empty())
        {
            account.subscription_type = Some(subscription_type);
        }
        save_auth_file(&auth)?;
        Ok(())
    } else {
        anyhow::bail!("No account with label '{}' found for profile update", label);
    }
}

/// Stable identity of a stored account (see [`crate::auth::AccountPin`]).
pub fn account_identity(account: &AnthropicAccount) -> Option<String> {
    crate::auth::account_store::account_identity(account.email.as_deref(), None, &account.refresh)
}

pub(super) fn resolve_pin_in(
    pin: &crate::auth::AccountPin,
    auth: &JcodeAuthFile,
) -> Option<String> {
    crate::auth::account_store::resolve_pin(
        pin,
        &auth.anthropic_accounts,
        |account| account.label.as_str(),
        account_identity,
        |account| account.record_id.as_deref(),
    )
}

/// Current label of the stored account a pin names (identity first, then label).
pub fn resolve_pin(pin: &crate::auth::AccountPin) -> Option<String> {
    let auth = load_auth_file().ok()?;
    resolve_pin_in(pin, &auth)
}

/// Stored default account (persisted active, else first). Unlike
/// [`active_account_label`] this ignores the one-shot runtime override.
pub fn default_account_label() -> Option<String> {
    let auth = load_auth_file().ok()?;
    crate::auth::account_store::default_account_label(
        auth.active_anthropic_account.as_deref(),
        &auth.anthropic_accounts,
        |account| account.label.as_str(),
    )
}

/// Build a pin (label plus identity) for the stored account at `label`.
pub fn pin_for_label(label: &str) -> Result<crate::auth::AccountPin> {
    let auth = load_auth_file()?;
    crate::auth::account_store::pin_for_label(
        label,
        &auth.anthropic_accounts,
        |account| account.label.as_str(),
        account_identity,
        |account| account.record_id.as_deref(),
        "No account with label '{}' found",
    )
}

/// Load credentials for a specific jcode account by label.
pub fn load_credentials_for_account(label: &str) -> Result<ClaudeCredentials> {
    let auth = load_auth_file()?;
    let account = auth
        .anthropic_accounts
        .iter()
        .find(|a| a.label == label)
        .with_context(|| format!("No account with label '{}'", label))?;

    Ok(ClaudeCredentials {
        access_token: account.access.clone(),
        refresh_token: account.refresh.clone(),
        expires_at: account.expires,
        scopes: account.scopes.clone(),
        subscription_type: account.subscription_type.clone(),
    })
}

pub(super) fn apply_refresh_account(
    auth: &mut JcodeAuthFile,
    expected: &AnthropicAccount,
    tokens: &crate::auth::oauth::OAuthTokens,
) -> Result<Vec<(String, String)>> {
    let expected_id = expected
        .record_id
        .as_ref()
        .context("Claude refresh record has no UUID")?;
    let matches = |account: &AnthropicAccount| {
        let known_email = |account: &AnthropicAccount| {
            account
                .email
                .as_deref()
                .map(str::trim)
                .filter(|email| !email.is_empty())
                .map(str::to_ascii_lowercase)
        };
        let conflicting_email = known_email(account)
            .zip(known_email(expected))
            .is_some_and(|(current, original)| current != original);
        account.refresh == expected.refresh && !conflicting_email
    };
    let mut initiators = auth
        .anthropic_accounts
        .iter()
        .filter(|account| account.record_id.as_ref() == Some(expected_id) && matches(account));
    initiators.next().ok_or_else(|| {
        anyhow::anyhow!(
            "Claude login changed while token refresh was pending; refreshed tokens were not saved"
        )
    })?;
    anyhow::ensure!(
        initiators.next().is_none(),
        "Claude refresh login is ambiguous; refreshed tokens were not saved"
    );
    let mut updated = Vec::new();
    for account in auth
        .anthropic_accounts
        .iter_mut()
        .filter(|account| matches(account))
    {
        let record = account
            .record_id
            .clone()
            .context("Claude refresh record has no UUID")?;
        auth.verified_refresh
            .push((record, account.refresh.clone()));
        updated.push((account.label.clone(), account.access.clone()));
        account.access = tokens.access_token.clone();
        account.refresh = tokens.refresh_token.clone();
        account.expires = tokens.expires_at;
        if !tokens.scopes.is_empty() {
            account.scopes = tokens.scopes.clone();
        }
    }
    Ok(updated)
}

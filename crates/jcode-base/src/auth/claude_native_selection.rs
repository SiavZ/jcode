// Purpose: Save an approved native snapshot and activate it against the selection observed before login.
// Invariants: Require a refresh grant, reuse proven predecessors and preserve unrelated active accounts.
// Outbound module/file tree:
// crates/jcode-base/src/auth/claude_native_selection.rs
// ├── crates/jcode-base/src/auth/account_pins.rs
// ├── crates/jcode-base/src/auth/account_store.rs
// ├── crates/jcode-base/src/auth/account_store/labels.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/claude/accounts.rs
// ├── crates/jcode-base/src/auth/claude/external.rs
// ├── crates/jcode-base/src/auth/claude_external_binding.rs
// ├── crates/jcode-base/src/auth/claude_external_refresh.rs
// ├── crates/jcode-base/src/auth/claude_saved_grants.rs
// ├── external: anyhow [runtime]
// └── external: uuid [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/claude_native_selection.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/claude_grant_store_part_1_tests.rs
// ├── crates/jcode-base/src/auth/claude_grant_store_tests.rs
// ├── crates/jcode-base/src/auth/claude_intermediate_grant_tests.rs
// ├── crates/jcode-base/src/auth/claude_publication_tests.rs
// ├── crates/jcode-base/src/auth/claude_saved_grants_tests.rs
// ├── crates/jcode-base/src/auth/claude_shared_grant_tests/admission.rs
// ├── crates/jcode-base/src/auth/claude_source_store_tests.rs
// └── crates/jcode-base/src/external_auth/import.rs
use super::*;
/// Active saved label and refresh generation observed before native sign-in.
pub fn native_import_selection() -> Result<(Option<String>, Option<String>)> {
    let auth = load_auth_file()?;
    let label = get_active_account_override().or(auth.active_anthropic_account);
    let refresh = label
        .as_ref()
        .and_then(|label| {
            auth.anthropic_accounts
                .iter()
                .find(|account| &account.label == label)
        })
        .map(|account| account.refresh.clone());
    Ok((label, refresh))
}

/// Activate a validated snapshot only if sign-in has not been superseded.
pub fn activate_native_credentials_if_unchanged(
    credentials: ClaudeCredentials,
    expected: &(Option<String>, Option<String>),
) -> Result<()> {
    let _store_lock = crate::auth::account_store::lock_home_store("auth.json")?;
    anyhow::ensure!(
        &native_import_selection()? == expected,
        "The saved Claude account selection changed during login. Retry to use this native login."
    );
    let label = import_native_credentials_into_account_from(credentials)?;
    set_active_account(&label)
}

/// Read Claude Code's native credentials once (Keychain or env token) and copy
/// them into a jcode-managed Anthropic account so future loads and token
/// refreshes are served from jcode's own `auth.json`.
///
/// This is the durable import path for the macOS Keychain: we do not want to
/// hit the Keychain on every request (it can prompt to unlock), so we snapshot
/// the credentials at import time. The OAuth refresh token is long-lived and
/// rotates into jcode's store on refresh, so the copy stays usable after the
/// original Claude Code token expires.
///
/// Returns the label of the account the credentials were stored under.
pub fn import_native_credentials_into_account() -> Result<String> {
    let creds = load_native_credentials()
        .context("Could not read Claude Code native credentials to import")?;
    import_native_credentials_into_account_from(creds)
}

/// Store the credential snapshot read after the user approved native import.
pub fn import_native_credentials_into_account_from(creds: ClaudeCredentials) -> Result<String> {
    if creds.refresh_token.trim().is_empty() {
        // Without a refresh token we cannot keep the account alive past the
        // current access token, so we do not persist a dead-end account.
        // The env-token path still works live via `load_claude_code_env_credentials`.
        anyhow::bail!(
            "Claude Code native credentials have no refresh token; nothing durable to import"
        );
    }

    // Never use the current login target: native reuse must not overwrite an
    // unrelated active account. Match an existing snapshot or allocate a label
    // from the latest store, skipping holes and arbitrary user labels.
    let _store_lock = crate::auth::account_store::lock_home_store("auth.json")?;
    let source = if native_source_allowed()
        && load_claude_code_env_credentials().is_some_and(|native| {
            native.access_token == creds.access_token && native.refresh_token == creds.refresh_token
        }) {
        ExternalClaudeRefreshSource::capture_login(&creds, &LoginSource::Native)?
    } else {
        ExternalClaudeRefreshSource::capture_optional(&creds.access_token, &creds.refresh_token)?
    };
    if source.is_none()
        && native_source_allowed()
        && let Some(pin) = saved_grants::native_admission(&creds)?
    {
        return crate::auth::account_pins::resolve_claude(&pin);
    }
    if let Some(source) = &source
        && let Some(pin) = source.saved_pin()
    {
        source.bind_saved(pin)?;
        return crate::auth::account_pins::resolve_claude(pin);
    }
    let creds = match &source {
        Some(source) => source.reload()?,
        None => creds,
    };
    let mut auth = load_auth_file()?;
    if let Some(account) = auth.anthropic_accounts.iter().find(|account| {
        account.access == creds.access_token && account.refresh == creds.refresh_token
    }) {
        return Ok(account.label.clone());
    }
    let mut index = 1;
    let label = loop {
        let candidate =
            crate::auth::account_store::canonical_account_label(ACCOUNT_LABEL_PREFIX, index);
        if !auth
            .anthropic_accounts
            .iter()
            .any(|account| account.label == candidate)
        {
            break candidate;
        }
        index += 1;
    };
    auth.anthropic_accounts.push(AnthropicAccount {
        record_id: Some(uuid::Uuid::new_v4().to_string()),
        label: label.clone(),
        access: creds.access_token,
        refresh: creds.refresh_token,
        expires: creds.expires_at,
        email: None,
        subscription_type: creds.subscription_type.or_else(|| Some("max".to_string())),
        scopes: creds.scopes,
    });
    if auth.active_anthropic_account.is_none() {
        auth.active_anthropic_account = Some(label.clone());
    }
    if let Some(source) = source {
        let account = auth
            .anthropic_accounts
            .iter()
            .find(|account| account.label == label)
            .context("Native admission record is unavailable")?;
        source.publish_account_admission(account, &auth, &account.refresh)?;
    } else {
        save_auth_file(&auth)?;
    }
    Ok(label)
}

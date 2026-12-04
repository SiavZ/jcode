//! Purpose: Reject native login activation after its observed saved selection changes.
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
    let _store_lock =
        crate::auth::account_store::lock_store(&crate::storage::jcode_dir()?, "auth.json")?;
    anyhow::ensure!(
        &native_import_selection()? == expected,
        "The saved Claude account selection changed during login. Retry to use this native login."
    );
    let label = import_native_credentials_into_account_from(credentials)?;
    set_active_account(&label)
}

//! Purpose: Load persistent saved-account proofs for credential exchange and startup selectors.
use super::{AccountPin, AccountScope, claude, codex};
use anyhow::{Context, Result};

pub fn claude_pin(label: &str) -> Result<AccountPin> {
    claude::pin_for_label(label)
}
pub fn openai_pin(label: &str) -> Result<AccountPin> {
    codex::pin_for_label(label)
}
pub fn resolve_claude(pin: &AccountPin) -> Result<String> {
    claude::resolve_pin(pin).context("Pinned Claude record is unavailable or ambiguous")
}
pub fn resolve_openai(pin: &AccountPin) -> Result<String> {
    codex::resolve_pin(pin).context("Pinned OpenAI record is unavailable or ambiguous")
}
pub fn load_claude(pin: &AccountPin) -> Result<(claude::ClaudeCredentials, String)> {
    let (credentials, label) = claude::load_credentials_scoped(AccountScope::Pinned(pin))?;
    Ok((
        credentials,
        label.context("Pinned Claude record has no label")?,
    ))
}
pub fn load_openai(pin: &AccountPin) -> Result<(codex::CodexCredentials, String)> {
    let (credentials, label) = codex::load_oauth_credentials_scoped(AccountScope::Pinned(pin))?;
    Ok((
        credentials,
        label.context("Pinned OpenAI record has no label")?,
    ))
}

pub fn claude_identity(account: &claude::AnthropicAccount) -> Option<String> {
    claude::account_identity(account)
}
pub fn openai_identity(account: &codex::OpenAiAccount) -> Option<String> {
    codex::account_identity(account)
}

#[cfg(test)]
#[path = "account_pins_fixture_tests.rs"]
pub(crate) mod tests;

pub fn normalize_claude_pin(pin: &AccountPin) -> Result<AccountPin> {
    claude_pin(&resolve_claude(pin)?)
}
pub fn normalize_openai_pin(pin: &AccountPin) -> Result<AccountPin> {
    openai_pin(&resolve_openai(pin)?)
}
pub fn normalize_claude_code_pin(pin: &AccountPin) -> Result<AccountPin> {
    let label = super::claude_code::resolve_pin(pin)
        .context("Pinned Claude Code instance is unavailable")?;
    super::claude_code::pin_for_label(&label)
}

/// Resolve and export the same immutable record under one home-pinned transaction.
pub fn export_cloud_pin(
    provider: super::transfer::TransferProvider,
    pin: &AccountPin,
) -> Result<super::transfer::CloudCredentialTransfer> {
    use super::transfer::{TransferProvider, export_cloud_account_at};
    let store = match provider {
        TransferProvider::Claude => "auth.json",
        TransferProvider::OpenAi => "openai-auth.json",
    };
    let _lock = super::account_store::lock_home_store(store)?;
    let current = match provider {
        TransferProvider::Claude => normalize_claude_pin(pin)?,
        TransferProvider::OpenAi => normalize_openai_pin(pin)?,
    };
    anyhow::ensure!(
        pin.record_id.is_none() || pin.record_id == current.record_id,
        "Pinned cloud account was replaced; retry the handoff"
    );
    Ok(export_cloud_account_at(
        &crate::storage::jcode_dir()?,
        provider,
        Some(&current.label),
    )?)
}

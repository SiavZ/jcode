// Purpose: Capture a pin or label before polling the supplied exchange and commit the response against that snapshot.
// Invariants: Recheck validation authority after the await and preserve the saved scopes when the exchange omitted them.
// Outbound module/file tree:
// crates/jcode-base/src/auth/claude_refresh_transaction/exchange.rs
// ├── crates/jcode-base/src/auth/account_pins.rs
// ├── crates/jcode-base/src/auth/claude_cli_completion/validation.rs
// ├── crates/jcode-base/src/auth/claude_external_binding.rs
// ├── crates/jcode-base/src/auth/claude_refresh_cas.rs
// ├── crates/jcode-base/src/auth/oauth/types.rs
// ├── external: anyhow [runtime]
// ├── external: jcode_provider_core [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/claude_refresh_transaction/exchange.rs
// ├── crates/jcode-base/src/auth/claude_external_refresh_part_1_tests.rs
// ├── crates/jcode-base/src/auth/claude_refresh_transaction.rs
// ├── crates/jcode-base/src/auth/claude_refresh_transaction_part_1_tests.rs
// ├── crates/jcode-base/src/auth/claude_refresh_transaction_tests.rs
// ├── crates/jcode-base/src/auth/claude_refresh_transaction_tests/aliases.rs
// └── crates/jcode-base/src/auth/oauth/claude_records.rs
use crate::auth::{claude as claude_auth, oauth::OAuthTokens};
use anyhow::{Context, Result};

pub(in crate::auth::oauth) async fn refresh_claude_pin_tokens_with(
    refresh_token: &str,
    pin: &jcode_provider_core::AccountPin,
    request: impl std::future::Future<Output = Result<OAuthTokens>>,
) -> Result<OAuthTokens> {
    let source = crate::auth::claude_cli_completion::validation_source()?;
    if let Some(source) = &source {
        source.reload()?;
        if source.saved_pin().is_some() {
            source.bind_saved(pin)?;
        }
    }
    let (label, expected) = claude_auth::capture_refresh_pin(pin, refresh_token)?;
    let mut tokens = request.await?;
    if let Some(source) = source {
        source.reload()?;
    }
    claude_auth::commit_captured_refresh(&label, Some(&expected), refresh_token, &tokens)?;
    if tokens.scopes.is_empty() {
        tokens.scopes = crate::auth::account_pins::load_claude(pin)?.0.scopes;
    }
    Ok(tokens)
}

pub(in crate::auth::oauth) async fn refresh_claude_tokens_with(
    refresh_token: &str,
    label: &str,
    request: impl std::future::Future<Output = Result<OAuthTokens>>,
) -> Result<OAuthTokens> {
    let source = crate::auth::claude_cli_completion::validation_source()?;
    if let Some(source) = &source {
        source.preflight_binding()?;
    }
    let original = source.as_ref().map(|source| source.reload()).transpose()?;
    let expected = claude_auth::capture_refresh_account(label, refresh_token)?;
    let tokens = request.await?;
    if let Some(source) = &source {
        source.reload()?;
        if expected.is_none()
            && source.commit_registered_admission(
                label,
                original
                    .as_ref()
                    .context("Claude validation source snapshot is unavailable")?,
                &tokens,
            )?
        {
            return Ok(tokens);
        }
    }
    claude_auth::commit_captured_refresh(label, expected.as_ref(), refresh_token, &tokens)?;
    Ok(tokens)
}

// Purpose: Refresh Claude grants and OpenAI records captured by source, scope or pin.
// Invariants: Recheck identity under coordinated refresh, respect rejected tokens and preserve the original source through rotation.
// Outbound module/file tree:
// crates/jcode-base/src/auth/oauth_source_refresh.rs
// ├── crates/jcode-base/src/auth/account_pins.rs
// ├── crates/jcode-base/src/auth/account_store.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/claude_cli_completion.rs
// ├── crates/jcode-base/src/auth/claude_refresh_transaction.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/auth/oauth.rs
// ├── crates/jcode-base/src/auth/oauth/claude_records.rs
// ├── crates/jcode-base/src/auth/oauth/claude_tokens.rs
// ├── crates/jcode-base/src/auth/oauth/openai_tokens.rs
// ├── crates/jcode-base/src/auth/oauth/types.rs
// ├── crates/jcode-base/src/auth/openai_refresh_pin.rs
// ├── crates/jcode-base/src/auth/refresh_coordinator.rs
// ├── crates/jcode-base/src/auth/refresh_state.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/oauth_source_refresh.rs
// ├── crates/jcode-base/src/auth/account_pin_tests.rs
// └── crates/jcode-base/src/auth/oauth.rs
//! Refresh the captured saved record or approved external grant without retargeting labels.
//! Follow the credential being served, independently of another window's default.
pub(super) use super::claude_records::{
    refresh_claude_account_with, refresh_claude_pin_with, refresh_claude_record_with,
};
use super::openai_tokens::{refresh_openai_tokens_at, request_openai_token_refresh};
use super::*;

pub async fn refresh_claude_tokens_for_source(
    access_token: &str,
    refresh_token: &str,
) -> Result<OAuthTokens> {
    // Keep token-exchange futures off the foreground provider stack.
    run_refresh_transaction(Box::pin(refresh_claude_source_with(
        access_token.to_owned(),
        refresh_token.to_owned(),
        |refresh| async move { request_claude_token_refresh(&refresh).await },
    )))
    .await
}

async fn refresh_claude_source_with<F: std::future::Future<Output = Result<OAuthTokens>> + Send>(
    access: String,
    observed: String,
    request: impl FnOnce(String) -> F + Send,
) -> Result<OAuthTokens> {
    if crate::auth::claude_cli_completion::validation_credentials()?.is_some() {
        return claude_refresh_cas::refresh_claude_tokens_for_account_with(&observed, "", request)
            .await;
    }
    let (pin, label) = {
        let _lock = crate::auth::account_store::lock_home_store("auth.json")?;
        let account = claude_auth::list_accounts()?.into_iter().find(|account| {
            (!access.is_empty() && account.access == access)
                || (!observed.is_empty() && account.refresh == observed)
        });
        match account {
            Some(account) => (
                Some(crate::auth::account_pins::claude_pin(&account.label)?),
                account.label,
            ),
            None => (None, claude_auth::next_account_label()?),
        }
    };
    match pin {
        Some(pin) => refresh_claude_pin_with(Some(pin), label, observed, request).await,
        None => {
            let source =
                claude_auth::ExternalClaudeRefreshSource::capture_tokens(&access, &observed)?;
            claude_refresh_cas::refresh_external_with(&observed, &source, request).await
        }
    }
}

/// Refresh OpenAI tokens for `scope`. `Pinned` refreshes and persists to the
/// pinned account's current label only. `Default` keeps the legacy behaviour
/// (active label, or an unstored external token).
pub async fn refresh_openai_tokens_scoped(
    refresh_token: &str,
    scope: crate::auth::AccountScope<'_>,
) -> Result<OAuthTokens> {
    match scope {
        crate::auth::AccountScope::Default => refresh_openai_tokens(refresh_token).await,
        crate::auth::AccountScope::Pinned(pin) => {
            let label = crate::auth::account_pins::resolve_openai(pin)?;
            let pin = crate::auth::account_pins::openai_pin(&label)?;
            let observed = refresh_token.to_owned();
            let token_url = openai_token_url();
            run_refresh_transaction(Box::pin(async move {
                refresh_openai_pin_at(pin, observed, &token_url, OPENAI_REFRESH_TIMEOUT).await
            }))
            .await
        }
    }
}

pub async fn refresh_openai_tokens_for_source(
    access_token: &str,
    refresh_token: &str,
) -> Result<OAuthTokens> {
    run_refresh_transaction(Box::pin(refresh_openai_source_at(
        access_token.to_owned(),
        refresh_token.to_owned(),
        openai::TOKEN_URL,
        OPENAI_REFRESH_TIMEOUT,
    )))
    .await
}

async fn refresh_openai_source_at(
    access: String,
    observed: String,
    token_url: &str,
    timeout: Duration,
) -> Result<OAuthTokens> {
    let pin = {
        let _lock = crate::auth::account_store::lock_home_store("openai-auth.json")?;
        crate::auth::codex::list_accounts()?
            .into_iter()
            .find(|account| {
                (!access.is_empty() && account.access_token == access)
                    || (!observed.is_empty() && account.refresh_token == observed)
            })
            .map(|account| crate::auth::account_pins::openai_pin(&account.label))
            .transpose()?
    };
    let Some(pin) = pin else {
        return refresh_openai_tokens_at(token_url, timeout, &observed, None).await;
    };
    refresh_openai_pin_at(pin, observed, token_url, timeout).await
}

pub(super) async fn refresh_openai_pin_at(
    pin: jcode_provider_core::AccountPin,
    observed: String,
    token_url: &str,
    timeout: Duration,
) -> Result<OAuthTokens> {
    crate::auth::refresh_coordinator::single_flight(
        crate::auth::refresh_coordinator::saved_account_key("openai", &pin)?,
        {
            let pin = pin.clone();
            move || {
                Some(
                    crate::auth::account_pins::load_openai(&pin).map(|(creds, _)| OAuthTokens {
                        access_token: creds.access_token,
                        refresh_token: creds.refresh_token,
                        expires_at: creds.expires_at.unwrap_or(0),
                        id_token: creds.id_token,
                        scopes: Vec::new(),
                    }),
                )
            }
        },
        |stored: &Result<OAuthTokens>| match stored {
            Ok(tokens) => {
                tokens.refresh_token != observed
                    && crate::auth::refresh_coordinator::expiry_is_fresh(tokens.expires_at)
            }
            Err(_) => true,
        },
        |stored| async {
            let stored = stored.transpose()?;
            let refresh = stored
                .as_ref()
                .map_or(observed.as_str(), |tokens| tokens.refresh_token.as_str());
            crate::auth::refresh_state::ensure_refresh_allowed(
                "openai",
                refresh,
                "Run `jcode login --provider openai` to sign in again.",
            )?;
            openai_refresh_cas::refresh_openai_pin_with(
                refresh,
                &pin,
                request_openai_token_refresh(token_url, timeout, refresh),
            )
            .await
            .map(Ok)
        },
    )
    .await?
}

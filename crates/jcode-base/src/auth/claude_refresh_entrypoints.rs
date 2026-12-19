// Purpose: Route selected, scoped, label and source refresh calls through owned OAuth transactions.
// Invariants: Keep the selected source and pin across asynchronous work and preserve validation context.
// Outbound module/file tree:
// crates/jcode-base/src/auth/claude_refresh_entrypoints.rs
// ├── crates/jcode-base/src/auth/account_pins.rs
// ├── crates/jcode-base/src/auth/claude_cli_completion/validation.rs
// ├── crates/jcode-base/src/auth/claude_external_binding.rs
// ├── crates/jcode-base/src/auth/claude_external_refresh.rs
// ├── crates/jcode-base/src/auth/claude_refresh_transaction.rs
// ├── crates/jcode-base/src/auth/claude_saved_grants.rs
// ├── crates/jcode-base/src/auth/oauth.rs
// ├── crates/jcode-base/src/auth/oauth/claude_records.rs
// ├── crates/jcode-base/src/auth/oauth/claude_tokens.rs
// ├── crates/jcode-base/src/auth/oauth/types.rs
// ├── external: anyhow [runtime]
// ├── external: jcode_provider_core [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/claude_refresh_entrypoints.rs
// ├── crates/jcode-base/src/auth/account_pin_tests.rs
// ├── crates/jcode-base/src/auth/claude_code/access.rs
// ├── crates/jcode-base/src/auth/oauth.rs
// ├── crates/jcode-base/src/usage/accessors.rs
// ├── crates/jcode-base/src/usage/account_fetch.rs
// ├── crates/jcode-base/src/usage/anthropic_fetch.rs
// ├── crates/jcode-base/src/usage/anthropic_reset.rs
// ├── crates/jcode-base/src/usage/anthropic_response.rs
// └── crates/jcode-base/src/usage/claude_refresh_source_tests.rs
//! Purpose: Keep public Claude refresh entrypoints tied to their captured source and owned task.
use super::*;
pub async fn refresh_claude_tokens(refresh_token: &str) -> Result<OAuthTokens> {
    let observed = refresh_token.to_owned();
    run_refresh_transaction(Box::pin(async move {
        claude_refresh_cas::refresh_selected_with(&observed, |token| async move {
            request_claude_token_refresh(&token).await
        })
        .await
    }))
    .await
}

/// Refresh only the saved account or approved external source captured at load time.
pub async fn refresh_claude_tokens_from_source(
    refresh_token: &str,
    source: &claude_auth::ClaudeRefreshSource,
) -> Result<OAuthTokens> {
    if crate::auth::claude_cli_completion::validation_credentials()?.is_some() {
        return refresh_claude_tokens_for_account(refresh_token, "").await;
    }
    refresh_claude_source_owned_with(
        refresh_token.to_owned(),
        source.clone(),
        |token| async move { request_claude_token_refresh(&token).await },
    )
    .await
}

pub(crate) async fn refresh_claude_source_owned_with<F, Fut>(
    observed: String,
    source: claude_auth::ClaudeRefreshSource,
    request: F,
) -> Result<OAuthTokens>
where
    F: FnOnce(String) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = Result<OAuthTokens>> + Send + 'static,
{
    run_refresh_transaction(Box::pin(async move {
        match source {
            claude_auth::ClaudeRefreshSource::External(source) => {
                claude_refresh_cas::refresh_external_with(&observed, &source, request).await
            }
            claude_auth::ClaudeRefreshSource::Account(pin) => {
                source_refresh::refresh_claude_pin_with(
                    Some(pin.clone()),
                    pin.label,
                    observed,
                    request,
                )
                .await
            }
            claude_auth::ClaudeRefreshSource::Saved(saved) => {
                let pin = saved.pin()?;
                let retained = saved.clone();
                let result = source_refresh::refresh_claude_pin_with(
                    Some(pin.clone()),
                    pin.label,
                    observed,
                    move |refresh| async move {
                        retained.reload()?;
                        let tokens = request(refresh).await?;
                        retained.reload()?;
                        Ok(tokens)
                    },
                )
                .await;
                saved.reload()?;
                result
            }
        }
    }))
    .await
}

/// Refresh Claude OAuth tokens for a specific account.
///
/// Serialized per account via the refresh coordinator: Anthropic rotates
/// refresh tokens, so two concurrent refreshes can otherwise persist a dead
/// refresh token and break the account.
pub async fn refresh_claude_tokens_for_account(
    refresh_token: &str,
    label: &str,
) -> Result<OAuthTokens> {
    let observed = refresh_token.to_owned();
    let label = label.to_owned();
    run_refresh_transaction(Box::pin(async move {
        claude_refresh_cas::refresh_claude_tokens_for_account_with(
            &observed,
            &label,
            |refresh| async move { request_claude_token_refresh(&refresh).await },
        )
        .await
    }))
    .await
}

/// Refresh the exact saved login captured by this session's pin.
pub async fn refresh_claude_tokens_scoped(
    refresh_token: &str,
    scope: crate::auth::AccountScope<'_>,
) -> Result<OAuthTokens> {
    match scope {
        crate::auth::AccountScope::Default => refresh_claude_tokens(refresh_token).await,
        crate::auth::AccountScope::Pinned(pin) => {
            let label = crate::auth::account_pins::resolve_claude(pin)?;
            let pin = crate::auth::account_pins::claude_pin(&label)?;
            let observed = refresh_token.to_owned();
            run_refresh_transaction(Box::pin(async move {
                source_refresh::refresh_claude_pin_with(
                    Some(pin),
                    label,
                    observed,
                    |token| async move { request_claude_token_refresh(&token).await },
                )
                .await
            }))
            .await
        }
    }
}

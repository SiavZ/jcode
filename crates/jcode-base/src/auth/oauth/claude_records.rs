// Purpose: Coordinate Claude refresh by account pin, shared grant key and captured saved record.
// Invariants: Recheck the grant after waiting, reload validation sources around exchange and record the outcome against the observed token.
// Outbound module/file tree:
// crates/jcode-base/src/auth/oauth/claude_records.rs
// ├── crates/jcode-base/src/auth/account_pins.rs
// ├── crates/jcode-base/src/auth/account_store.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/claude_cli_completion.rs
// ├── crates/jcode-base/src/auth/claude_refresh_transaction/exchange.rs
// ├── crates/jcode-base/src/auth/oauth/types.rs
// ├── crates/jcode-base/src/auth/refresh_coordinator.rs
// ├── crates/jcode-base/src/auth/refresh_state.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/oauth/claude_records.rs
// ├── crates/jcode-base/src/auth/claude_refresh_entrypoints.rs
// ├── crates/jcode-base/src/auth/claude_refresh_transaction.rs
// ├── crates/jcode-base/src/auth/oauth.rs
// └── crates/jcode-base/src/auth/oauth_source_refresh.rs
use super::{OAuthTokens, claude_auth, claude_refresh_cas};
use anyhow::Result;

pub(super) async fn refresh_claude_account_with<
    F: std::future::Future<Output = Result<OAuthTokens>>,
>(
    observed: String,
    label: String,
    request: impl FnOnce(String) -> F,
) -> Result<OAuthTokens> {
    let pin = {
        let _lock = crate::auth::account_store::lock_home_store("auth.json")?;
        if claude_auth::list_accounts()?
            .iter()
            .any(|account| account.label == label)
        {
            Some(crate::auth::account_pins::claude_pin(&label)?)
        } else {
            None
        }
    };
    refresh_claude_pin_with(pin, label, observed, request).await
}

pub(super) async fn refresh_claude_pin_with<
    F: std::future::Future<Output = Result<OAuthTokens>>,
>(
    pin: Option<jcode_provider_core::AccountPin>,
    label: String,
    observed: String,
    request: impl FnOnce(String) -> F,
) -> Result<OAuthTokens> {
    let mut request = Some(request);
    loop {
        let before = match &pin {
            Some(pin) => {
                if crate::auth::claude_cli_completion::validation_credentials()?.is_none() {
                    claude_auth::prepare_saved_refresh(pin)?;
                }
                crate::auth::account_pins::load_claude(pin)?.0.refresh_token
            }
            None => crate::auth::claude_cli_completion::validation_credentials()?
                .map_or_else(|| observed.clone(), |tokens| tokens.refresh_token),
        };
        let key = claude_auth::grant_flight_key(&before)?;
        let pending = &mut request;
        let result = crate::auth::refresh_coordinator::single_flight(
            key.clone(),
            || None,
            |_| false,
            |_| async {
                let current = match &pin {
                    Some(pin) => crate::auth::account_pins::load_claude(pin)?.0.refresh_token,
                    None => crate::auth::claude_cli_completion::validation_credentials()?
                        .map_or_else(|| observed.clone(), |tokens| tokens.refresh_token),
                };
                if claude_auth::grant_flight_key(&current)? != key {
                    return Ok(None);
                }
                let request = pending.take().ok_or_else(|| {
                    anyhow::anyhow!("Claude refresh request was already consumed")
                })?;
                let source = crate::auth::claude_cli_completion::validation_source()?;
                if let Some(source) = &source {
                    source.reload()?;
                }
                let result = refresh_claude_record_with(
                    pin.clone(),
                    label.clone(),
                    observed.clone(),
                    request,
                )
                .await?;
                if let Some(source) = source {
                    source.reload()?;
                }
                Ok(Some(result))
            },
        )
        .await?;
        if let Some(tokens) = result {
            return Ok(tokens);
        }
    }
}

pub(super) async fn refresh_claude_record_with<
    F: std::future::Future<Output = Result<OAuthTokens>>,
>(
    pin: Option<jcode_provider_core::AccountPin>,
    label: String,
    observed: String,
    request: impl FnOnce(String) -> F,
) -> Result<OAuthTokens> {
    let validating = crate::auth::claude_cli_completion::validation_credentials()?.is_some();
    let key = match &pin {
        Some(pin) => crate::auth::refresh_coordinator::saved_account_key("claude", pin)?,
        None => format!("claude:{label}"),
    };
    let result = crate::auth::refresh_coordinator::single_flight(
        key,
        {
            let pin = pin.clone();
            let label = label.clone();
            move || {
                if pin.is_none() && validating {
                    return claude_auth::list_accounts()
                        .map(|accounts| {
                            accounts
                                .into_iter()
                                .find(|account| account.label == label)
                                .map(|account| OAuthTokens {
                                    access_token: account.access,
                                    refresh_token: account.refresh,
                                    expires_at: account.expires,
                                    id_token: None,
                                    scopes: account.scopes,
                                })
                        })
                        .transpose();
                }
                pin.map(|pin| {
                    if !validating {
                        claude_auth::prepare_saved_refresh(&pin)?;
                    }
                    crate::auth::account_pins::load_claude(&pin).map(|(creds, _)| OAuthTokens {
                        access_token: creds.access_token,
                        refresh_token: creds.refresh_token,
                        expires_at: creds.expires_at,
                        id_token: None,
                        scopes: creds.scopes,
                    })
                })
            }
        },
        |stored: &Result<OAuthTokens>| match stored {
            Ok(tokens) => {
                !validating
                    && tokens.refresh_token != observed
                    && crate::auth::refresh_coordinator::expiry_is_fresh(tokens.expires_at)
            }
            Err(_) => true,
        },
        |stored| async {
            let stored = stored.transpose()?;
            let observed = if let Some(expected) =
                crate::auth::claude_cli_completion::validation_credentials()?
            {
                if let Some(stored) = &stored {
                    anyhow::ensure!(
                        stored.access_token == expected.access_token
                            && stored.refresh_token == expected.refresh_token,
                        "Claude validation login changed while waiting for refresh"
                    );
                    if stored.refresh_token != observed
                        && crate::auth::refresh_coordinator::expiry_is_fresh(stored.expires_at)
                    {
                        return Ok(Ok(stored.clone()));
                    }
                }
                expected.refresh_token
            } else {
                observed.clone()
            };
            let refresh = stored
                .as_ref()
                .map_or(observed.as_str(), |tokens| tokens.refresh_token.as_str());
            crate::auth::refresh_state::ensure_refresh_allowed(
                "claude",
                refresh,
                "Run `/login claude` to sign in again.",
            )?;
            let request = request(refresh.to_owned());
            match &pin {
                Some(pin) => {
                    claude_refresh_cas::refresh_claude_pin_tokens_with(refresh, pin, request).await
                }
                None => {
                    claude_refresh_cas::refresh_claude_tokens_with(refresh, &label, request).await
                }
            }
            .map(Ok)
        },
    )
    .await
    .and_then(|result| result);
    crate::auth::refresh_state::record_refresh_outcome("claude", &observed, &result);
    result
}

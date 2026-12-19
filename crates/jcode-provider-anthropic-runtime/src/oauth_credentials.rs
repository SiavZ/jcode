// Purpose: Reload scoped Claude credentials and reconcile refresh results with live account changes.
// Invariants: Check source identity and validity again before publishing a refreshed bearer.
// Outbound module/file tree:
// crates/jcode-provider-anthropic-runtime/src/oauth_credentials.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-provider-anthropic-runtime/src/lib.rs
// ├── crates/jcode-provider-anthropic-runtime/src/oauth_credentials_tests.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-anthropic-runtime/src/oauth_credentials.rs
// ├── crates/jcode-provider-anthropic-runtime/src/account_binding_tests.rs
// ├── crates/jcode-provider-anthropic-runtime/src/anthropic_tests/accounts.rs
// ├── crates/jcode-provider-anthropic-runtime/src/catalog.rs
// ├── crates/jcode-provider-anthropic-runtime/src/credentials.rs
// ├── crates/jcode-provider-anthropic-runtime/src/lib.rs
// ├── crates/jcode-provider-anthropic-runtime/src/lib_stream_retries.rs
// ├── crates/jcode-provider-anthropic-runtime/src/oauth_credentials_tests.rs
// └── crates/jcode-provider-anthropic-runtime/src/transport.rs
//! Purpose: Resolve each live Claude credential and guard refresh cache publication.

use super::*;

/// Resolve the Claude OAuth access token for a request.
///
/// The stored credential is re-read on every call (a few small local file
/// reads, no network). The in-memory cache is only reused while it was
/// derived from the credential that is stored right now, so a same-label
/// relogin, `/accounts switch`, or an external Claude Code relogin reaches
/// every live session, fork, and retry without a restart.
pub(super) async fn resolve_oauth_access_token(
    credentials: &Arc<RwLock<Option<CachedCredentials>>>,
    account_pin: &AccountPinSlot,
) -> Result<(String, bool)> {
    let (fresh_creds, refresh_source) = {
        let cached = credentials.read().await;
        let current = load_scoped_claude_credentials_with_source(account_pin)?;
        ensure_inference_scope(&current.0)?;
        if let Some(creds) = cached.as_ref() {
            let source = (
                current.0.access_token.clone(),
                current.0.refresh_token.clone(),
            );
            if creds.source == source
                && creds.expires_at > chrono::Utc::now().timestamp_millis() + 300_000
            {
                return Ok((creds.access_token.clone(), true));
            }
            if creds.source != source {
                auth::credential_signal::bump();
            }
        }
        current
    };
    let source = (
        fresh_creds.access_token.clone(),
        fresh_creds.refresh_token.clone(),
    );

    let now = chrono::Utc::now().timestamp_millis();

    // A refresh token the provider already rejected as unrecoverable cannot
    // start working again. Retrying it added a doomed network round-trip to
    // the critical path of every single turn, so fail straight through to the
    // caller's API-key fallback instead. Rejection blocks refresh, not a
    // still-live access token, which falls through to be cached and used.
    let rejected = !fresh_creds.refresh_token.is_empty()
        && auth::refresh_state::refresh_token_is_known_rejected(
            "claude",
            &fresh_creds.refresh_token,
        );
    if rejected && fresh_creds.expires_at <= now {
        anyhow::bail!(
            "Claude OAuth refresh token was previously rejected by Anthropic and cannot be refreshed. Run `jcode login --provider claude` to mint a fresh token."
        );
    }

    // Check if token needs refresh (expired or expiring within 5 minutes)
    if !rejected && fresh_creds.expires_at < now + 300_000 && !fresh_creds.refresh_token.is_empty()
    {
        jcode_base::logging::info("OAuth token expired or expiring soon, attempting refresh...");

        match oauth::refresh_claude_tokens_from_source(&fresh_creds.refresh_token, &refresh_source)
            .await
        {
            Ok(refreshed) => {
                jcode_base::logging::info("OAuth token refreshed successfully");
                return Ok((
                    commit_claude_refresh(credentials, account_pin, source, refreshed).await?,
                    true,
                ));
            }
            Err(e) => {
                if let Some(token) = replacement_after_refresh_failure(account_pin, &source)? {
                    return Ok((token, true));
                }
                jcode_base::logging::error(&format!("OAuth token refresh failed: {}", e));
                // A still-unexpired token may remain usable until its
                // actual expiry even when a proactive refresh fails. Once
                // expired, however, returning it only guarantees a 401 and
                // prevents Auto mode from trying its API-key fallback.
                if fresh_creds.expires_at <= now {
                    anyhow::bail!("Claude OAuth token is expired and refresh failed: {e:#}");
                }
            }
        }
    }

    if fresh_creds.expires_at <= now {
        anyhow::bail!(
            "Claude OAuth token is expired and no usable refresh token is available. Run `jcode login --provider claude` to refresh OAuth credentials"
        );
    }

    // Cache and return the still-usable loaded credentials.
    let mut cached = credentials.write().await;
    *cached = Some(CachedCredentials {
        access_token: fresh_creds.access_token.clone(),
        refresh_token: fresh_creds.refresh_token,
        expires_at: fresh_creds.expires_at,
        source,
    });

    Ok((fresh_creds.access_token, true))
}
pub(super) async fn force_refresh_oauth_token(
    credentials: Arc<RwLock<Option<CachedCredentials>>>,
    account_pin: AccountPinSlot,
) -> Result<String> {
    // Always start from the stored credential: after a relogin or account
    // switch the cache still holds the previous account's refresh token, and
    // refreshing that would mint a token for the wrong account.
    let (loaded, refresh_source) = {
        let mut cached = credentials.write().await;
        let current = load_scoped_claude_credentials_with_source(&account_pin)
            .context("Failed to load Claude credentials for forced refresh")?;
        ensure_inference_scope(&current.0)?;
        let source = (
            current.0.access_token.clone(),
            current.0.refresh_token.clone(),
        );
        if cached.as_ref().is_some_and(|creds| creds.source != source)
            && !current.0.access_token.is_empty()
            && current.0.expires_at > chrono::Utc::now().timestamp_millis() + 300_000
        {
            *cached = Some(CachedCredentials {
                access_token: current.0.access_token.clone(),
                refresh_token: current.0.refresh_token.clone(),
                expires_at: current.0.expires_at,
                source,
            });
            return Ok(current.0.access_token);
        }
        current
    };
    let source = (loaded.access_token.clone(), loaded.refresh_token.clone());
    // A token we refreshed ourselves (e.g. from an external source that is not
    // rewritten on refresh) rotates the refresh token, so prefer the cached one
    // only while it still derives from the stored credential.
    let refresh_from_cache = {
        let cached = credentials.read().await;
        cached
            .as_ref()
            .filter(|c| c.source == source)
            .map(|c| c.refresh_token.clone())
            .filter(|t| !t.is_empty())
    };
    let refresh_token = match refresh_from_cache {
        Some(token) => token,
        None if loaded.refresh_token.is_empty() => {
            anyhow::bail!("No refresh token available in Claude credentials");
        }
        None => loaded.refresh_token,
    };

    let refreshed =
        match oauth::refresh_claude_tokens_from_source(&refresh_token, &refresh_source).await {
            Ok(refreshed) => refreshed,
            Err(err) => {
                if let Some(token) = replacement_after_refresh_failure(&account_pin, &source)? {
                    return Ok(token);
                }
                anyhow::bail!("OAuth refresh endpoint rejected the refresh token: {err:#}");
            }
        };

    commit_claude_refresh(&credentials, &account_pin, source, refreshed).await
}

/// Load the Claude credential this provider instance should use right now:
/// the pinned jcode account when pinned, otherwise the default resolution
/// (identical to [`auth::claude::load_credentials`]). Returns the label a
/// refresh must persist to, and records the resolved label on the slot.
///
/// Missing or replaced pins fail closed; a selected saved account never follows
/// the default login through a stale label.
pub(super) fn load_scoped_claude_credentials(
    account_pin: &AccountPinSlot,
) -> Result<(auth::claude::ClaudeCredentials, String)> {
    load_scoped_claude_credentials_with_source(account_pin).map(|(credentials, source)| {
        let label = match source.account_label() {
            Some(label) => label.to_owned(),
            None => String::new(),
        };
        (credentials, label)
    })
}

fn load_scoped_claude_credentials_with_source(
    account_pin: &AccountPinSlot,
) -> Result<(
    auth::claude::ClaudeCredentials,
    auth::claude::ClaudeRefreshSource,
)> {
    if let Some(pin) = account_pin.get() {
        match auth::claude::load_credentials_scoped(AccountScope::Pinned(&pin)) {
            Ok((creds, Some(label))) => {
                // Upgrade legacy pins before the exchange can await external work.
                let captured = auth::claude::pin_for_label(&label)?;
                let source = auth::claude::source_for_pin(&captured)?;
                account_pin.set_resolved_label(Some(label));
                return Ok((creds, source));
            }
            Ok((_, None)) => anyhow::bail!("Pinned Claude scope did not resolve a label"),
            Err(err)
                if pin.record_id.is_none()
                    && err
                        .downcast_ref::<auth::account_store::PinnedAccountMissing>()
                        .is_some() =>
            {
                jcode_base::logging::warn(&format!(
                    "{err}; this session falls back to the default Claude account"
                ));
                account_pin.set(None);
            }
            Err(err) => return Err(err.context("Failed to load pinned Claude credentials")),
        }
    }
    let (credentials, source) = auth::claude::load_credentials_with_source()
        .context("Failed to load Claude credentials")?;
    account_pin.set_resolved_label(source.account_label().map(str::to_owned));
    Ok((credentials, source))
}

/// Write a finished Claude refresh into the session cache and return the
/// bearer the caller should use.
///
/// The login can change while the refresh awaits the OAuth response. The
/// result is only cached while the stored credential is still the one the
/// refresh started from (an external login that is not rewritten on refresh)
/// or the refreshed tokens themselves (a stored account whose refresh was
/// persisted). Otherwise another login is active now: leave the cache alone
/// and return that login's token instead of the old account's bearer.
pub(super) async fn commit_claude_refresh(
    credentials: &Arc<RwLock<Option<CachedCredentials>>>,
    account_pin: &AccountPinSlot,
    source: (String, String),
    refreshed: oauth::OAuthTokens,
) -> Result<String> {
    let mut cached = credentials.write().await;
    let (stored, _) = load_scoped_claude_credentials(account_pin)?;
    ensure_inference_scope(&stored)?;
    let stored_source = (stored.access_token.clone(), stored.refresh_token.clone());
    let persisted_refresh = stored.access_token == refreshed.access_token
        && stored.refresh_token == refreshed.refresh_token;
    if stored_source != source && !persisted_refresh {
        anyhow::ensure!(
            !stored.access_token.is_empty()
                && stored.expires_at > chrono::Utc::now().timestamp_millis(),
            "Claude login changed during refresh; retry with the current login"
        );
        return Ok(stored.access_token);
    }
    *cached = Some(CachedCredentials {
        access_token: refreshed.access_token.clone(),
        refresh_token: refreshed.refresh_token,
        expires_at: refreshed.expires_at,
        source: if persisted_refresh {
            stored_source
        } else {
            source
        },
    });
    Ok(refreshed.access_token)
}

fn replacement_after_refresh_failure(
    account_pin: &AccountPinSlot,
    source: &(String, String),
) -> Result<Option<String>> {
    let (current, _) = load_scoped_claude_credentials(account_pin)?;
    if current.access_token == source.0 && current.refresh_token == source.1 {
        return Ok(None);
    }
    ensure_inference_scope(&current)?;
    anyhow::ensure!(
        !current.access_token.is_empty()
            && current.expires_at > chrono::Utc::now().timestamp_millis(),
        "Claude login changed during refresh; retry with the current login"
    );
    Ok(Some(current.access_token))
}

fn ensure_inference_scope(credentials: &auth::claude::ClaudeCredentials) -> Result<()> {
    anyhow::ensure!(
        credentials.scopes.is_empty() || oauth::claude_scopes_have_inference(&credentials.scopes),
        "Claude OAuth credentials are missing the required user:inference scope; sign in again"
    );
    Ok(())
}

#[cfg(test)]
#[path = "oauth_credentials_tests.rs"]
mod tests;

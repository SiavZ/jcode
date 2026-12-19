// Purpose: Save OpenAI tokens and coordinate bounded refresh of active or explicitly labeled accounts.
// Invariants: Bound response headers and body under one deadline, reuse fresh concurrent rotations and commit only against the captured account.
// Outbound module/file tree:
// crates/jcode-base/src/auth/oauth/openai_tokens.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/oauth.rs
// ├── crates/jcode-base/src/auth/oauth/types.rs
// ├── crates/jcode-base/src/auth/refresh_coordinator.rs
// ├── crates/jcode-base/src/auth/refresh_state.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// └── external: urlencoding [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/oauth/openai_tokens.rs
// ├── crates/jcode-base/src/auth/oauth.rs
// ├── crates/jcode-base/src/auth/oauth_refresh_cas_tests.rs
// ├── crates/jcode-base/src/auth/oauth_source_refresh.rs
// ├── crates/jcode-base/src/auth/oauth_tests/basic.rs
// ├── crates/jcode-base/src/auth/oauth_tests/openai_refresh_deadline.rs
// ├── crates/jcode-base/src/usage/openai_reset.rs
// └── crates/jcode-base/src/usage/provider_fetch.rs
use super::*;

/// Save OpenAI tokens to auth file
pub fn save_openai_tokens(tokens: &OAuthTokens) -> Result<()> {
    let label = crate::auth::codex::login_target_label(None)?;
    save_openai_tokens_for_account(tokens, &label)
}

/// Save OpenAI tokens for a specific stored account label.
pub fn save_openai_tokens_for_account(tokens: &OAuthTokens, label: &str) -> Result<()> {
    crate::auth::codex::upsert_account_from_tokens(
        label,
        &tokens.access_token,
        &tokens.refresh_token,
        tokens.id_token.clone(),
        Some(tokens.expires_at),
    )?;
    Ok(())
}

/// End-to-end budget for one OpenAI token refresh exchange: connection,
/// request upload, response headers, and the full response body. The token
/// endpoint normally answers in well under a second. The shared HTTP client
/// only bounds connection setup, so without this a server that accepts the
/// request and then withholds headers or stalls mid-body would block the
/// refresh (and every caller queued behind the per-account refresh lock)
/// indefinitely.
pub const OPENAI_REFRESH_TIMEOUT: Duration = Duration::from_secs(30);

/// Refresh OpenAI/Codex OAuth tokens
pub async fn refresh_openai_tokens(refresh_token: &str) -> Result<OAuthTokens> {
    // External token (not stored in jcode auth) has no label: nothing on disk
    // to coordinate against, refresh directly.
    refresh_openai_tokens_at(
        &openai_token_url(),
        OPENAI_REFRESH_TIMEOUT,
        refresh_token,
        crate::auth::codex::active_account_label(),
    )
    .await
}

/// Stored OpenAI tokens for `label`, expressed as [`OAuthTokens`].
pub(super) fn stored_openai_tokens(label: &str) -> Option<OAuthTokens> {
    let accounts = match crate::auth::codex::list_accounts() {
        Ok(accounts) => accounts,
        Err(error) => {
            crate::logging::debug(&format!("Cannot reload stored OpenAI accounts: {error}"));
            return None;
        }
    };
    let account = accounts
        .into_iter()
        .find(|account| account.label == label)?;
    Some(OAuthTokens {
        access_token: account.access_token,
        refresh_token: account.refresh_token,
        expires_at: account.expires_at.unwrap_or(0),
        id_token: account.id_token,
        scopes: Vec::new(),
    })
}

/// Refresh OpenAI/Codex OAuth tokens for a specific stored account label.
///
/// Serialized per account via the refresh coordinator: OpenAI rotates
/// refresh tokens, so two concurrent refreshes can otherwise persist a dead
/// refresh token and break the account.
pub async fn refresh_openai_tokens_for_account(
    refresh_token: &str,
    label: &str,
) -> Result<OAuthTokens> {
    refresh_openai_tokens_at(
        &openai_token_url(),
        OPENAI_REFRESH_TIMEOUT,
        refresh_token,
        Some(label.to_string()),
    )
    .await
}

pub(super) async fn refresh_openai_tokens_at(
    token_url: &str,
    timeout: Duration,
    refresh_token: &str,
    label: Option<String>,
) -> Result<OAuthTokens> {
    let token_url = token_url.to_string();
    let observed_refresh = refresh_token.to_string();
    // The per-account single-flight lock lives inside the transaction task, so
    // a cancelled caller cannot release it while a rotation is still in
    // flight and let a second refresh race with the same refresh token.
    run_refresh_transaction(async move {
        let Some(label) = label else {
            return refresh_openai_tokens_inner(&token_url, timeout, &observed_refresh, None).await;
        };
        crate::auth::refresh_coordinator::single_flight(
            format!("openai:{label}"),
            {
                let label = label.clone();
                move || stored_openai_tokens(&label)
            },
            {
                let observed = observed_refresh.clone();
                move |stored: &OAuthTokens| {
                    stored.refresh_token != observed
                        && crate::auth::refresh_coordinator::expiry_is_fresh(stored.expires_at)
                }
            },
            move |stored: Option<OAuthTokens>| async move {
                // Prefer the newest stored refresh token over the caller's
                // possibly stale observation.
                let token = stored
                    .map(|tokens| tokens.refresh_token)
                    .filter(|token| !token.is_empty())
                    .unwrap_or(observed_refresh);
                // A long-lived daemon may still remember a rejected token after
                // /cloud imported a rotated credential. Check the effective
                // disk token, not the stale caller snapshot, after reloading.
                crate::auth::refresh_state::ensure_refresh_allowed(
                    "openai",
                    &token,
                    "Run `jcode login --provider openai` to mint a fresh token.",
                )?;
                refresh_openai_tokens_inner(&token_url, timeout, &token, Some(&label)).await
            },
        )
        .await
    })
    .await
}

/// POST the refresh grant and read the complete response within `timeout`.
///
/// Errors never include the request body, tokens, or the success response.
pub(super) async fn request_openai_token_refresh(
    token_url: &str,
    timeout: Duration,
    refresh_token: &str,
) -> Result<OAuthTokens> {
    use std::sync::atomic::{AtomicBool, Ordering};

    let headers_received = AtomicBool::new(false);
    let exchange = async {
        let resp = crate::provider::shared_http_client()
            .post(token_url)
            .header("Content-Type", "application/x-www-form-urlencoded")
            .body(format!(
                "grant_type=refresh_token&client_id={}&refresh_token={}",
                openai::CLIENT_ID,
                urlencoding::encode(refresh_token)
            ))
            .send()
            .await
            .map_err(|err| anyhow::anyhow!("OpenAI token refresh request failed: {err}"))?;
        headers_received.store(true, Ordering::SeqCst);
        let status = resp.status();
        let body = resp.bytes().await.map_err(|err| {
            anyhow::anyhow!("OpenAI token refresh response body failed (status {status}): {err}")
        })?;
        anyhow::Ok((status, body))
    };
    let (status, body) = match tokio::time::timeout(timeout, exchange).await {
        Ok(result) => result?,
        Err(_) => {
            let phase = if headers_received.load(Ordering::SeqCst) {
                "response body"
            } else {
                "response headers"
            };
            // The server may already have rotated the refresh token. The
            // stored token is left untouched: if it was rotated, the next
            // refresh is rejected and recorded as terminal, instead of being
            // guessed at or reset here.
            anyhow::bail!(
                "OpenAI token refresh timed out after {}s waiting for {phase}; \
                 the remote rotation outcome is unknown",
                timeout.as_secs_f32()
            );
        }
    };

    if !status.is_success() {
        anyhow::bail!(
            "OpenAI token refresh failed: {}",
            String::from_utf8_lossy(&body)
        );
    }

    #[derive(Deserialize)]
    struct TokenResponse {
        access_token: String,
        refresh_token: String,
        expires_in: i64,
        id_token: Option<String>,
    }

    // serde_json errors report only a position, never the credential body.
    let tokens: TokenResponse = serde_json::from_slice(&body)
        .map_err(|err| anyhow::anyhow!("OpenAI token refresh returned malformed JSON: {err}"))?;
    let expires_at = chrono::Utc::now().timestamp_millis() + (tokens.expires_in * 1000);
    Ok(OAuthTokens {
        access_token: tokens.access_token,
        refresh_token: tokens.refresh_token,
        expires_at,
        id_token: tokens.id_token,
        scopes: Vec::new(),
    })
}

async fn refresh_openai_tokens_inner(
    token_url: &str,
    timeout: Duration,
    refresh_token: &str,
    label: Option<&str>,
) -> Result<OAuthTokens> {
    refresh_openai_tokens_with(
        refresh_token,
        label,
        request_openai_token_refresh(token_url, timeout, refresh_token),
    )
    .await
}

pub(super) async fn refresh_openai_tokens_with(
    refresh_token: &str,
    label: Option<&str>,
    request: impl std::future::Future<Output = Result<OAuthTokens>>,
) -> Result<OAuthTokens> {
    let result: Result<OAuthTokens> = async {
        // Capture before HTTP yields. A later lookup of this label can name
        // an entirely different login, regardless of the runtime cache guard.
        let expected = label
            .map(|label| crate::auth::codex::capture_refresh_account(label, refresh_token))
            .transpose()?;
        let oauth_tokens = request.await?;

        if let Some(expected) = expected {
            crate::auth::codex::commit_refresh_account(&expected, &oauth_tokens)?;
        } else {
            crate::logging::info(
                "Refreshed OpenAI/Codex tokens from an external source without storing them in jcode auth",
            );
        }
        Ok(oauth_tokens)
    }
    .await;

    // Route through the shared outcome recorder so a permanently invalidated
    // OpenAI refresh token lands in the terminal `Rejected` state instead of
    // being force-refreshed by every background catalog sweep forever.
    crate::auth::refresh_state::record_refresh_outcome("openai", refresh_token, &result);

    result
}

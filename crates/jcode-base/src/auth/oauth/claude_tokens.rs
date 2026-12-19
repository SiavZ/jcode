// Purpose: Load and save Claude tokens and request refresh grants with supported scopes.
// Invariants: Preserve saved account metadata, retry scope rejection without an explicit scope and retain the prior refresh token if absent in the response.
// Outbound module/file tree:
// crates/jcode-base/src/auth/oauth/claude_tokens.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/oauth.rs
// ├── crates/jcode-base/src/auth/oauth/types.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/usage.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: serde [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/oauth/claude_tokens.rs
// ├── crates/jcode-base/src/auth/claude_refresh_entrypoints.rs
// ├── crates/jcode-base/src/auth/oauth.rs
// ├── crates/jcode-base/src/auth/oauth/claude_login.rs
// ├── crates/jcode-base/src/auth/oauth_source_refresh.rs
// ├── crates/jcode-base/src/auth/oauth_tests/basic.rs
// ├── crates/jcode-base/src/auth/oauth_tests/flow.rs
// └── crates/jcode-base/src/usage/anthropic_response.rs
use super::*;

pub(super) fn parse_oauth_scopes(scope: Option<&str>) -> Vec<String> {
    scope
        .unwrap_or("")
        .split_whitespace()
        .filter(|scope| !scope.trim().is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

pub fn claude_scopes_have_inference(scopes: &[String]) -> bool {
    scopes.iter().any(|scope| {
        matches!(
            scope.as_str(),
            "user:inference"
                | "user:ccr_inference"
                | "user:voice"
                | "org:service_key_inference"
                | "workspace:developer"
                | "workspace:inference"
        )
    })
}

pub(super) fn ensure_claude_inference_scope(scopes: &[String], action: &str) -> Result<()> {
    if scopes.is_empty() || claude_scopes_have_inference(scopes) {
        return Ok(());
    }

    anyhow::bail!(
        "Claude OAuth {} returned a token without the required user:inference scope (scopes: {}). Re-run `jcode login --provider claude` so jcode opens the Claude.ai OAuth flow, or import/use a fresh Claude Code login.",
        action,
        scopes.join(" ")
    )
}

/// Save Claude tokens to jcode's credentials file (active account or first numbered account).
pub fn save_claude_tokens(tokens: &OAuthTokens) -> Result<()> {
    let label = claude_auth::login_target_label(None)?;
    save_claude_tokens_for_account(tokens, &label)
}

/// Save Claude tokens for a specific stored account label.
pub fn save_claude_tokens_for_account(tokens: &OAuthTokens, label: &str) -> Result<()> {
    let existing = claude_auth::list_accounts()?
        .into_iter()
        .find(|account| account.label == label);
    let scopes = if tokens.scopes.is_empty() {
        existing
            .as_ref()
            .map(|account| account.scopes.clone())
            .unwrap_or_default()
    } else {
        tokens.scopes.clone()
    };
    let account = claude_auth::AnthropicAccount {
        record_id: None,
        label: label.to_string(),
        access: tokens.access_token.clone(),
        refresh: tokens.refresh_token.clone(),
        expires: tokens.expires_at,
        email: existing.as_ref().and_then(|account| account.email.clone()),
        subscription_type: existing.and_then(|account| account.subscription_type),
        scopes,
    };
    claude_auth::upsert_account(account)?;
    crate::usage::invalidate_anthropic_usage_auth_failure(label);
    Ok(())
}

/// Load Claude tokens from jcode's credentials file (active account).
pub fn load_claude_tokens() -> Result<OAuthTokens> {
    if let Ok(creds) = claude_auth::load_credentials() {
        return Ok(OAuthTokens {
            access_token: creds.access_token,
            refresh_token: creds.refresh_token,
            expires_at: creds.expires_at,
            id_token: None,
            scopes: creds.scopes,
        });
    }

    anyhow::bail!("No Claude Max OAuth credentials found. Run 'jcode login --provider claude'.");
}

/// Load Claude tokens for a specific stored account label.
pub fn load_claude_tokens_for_account(label: &str) -> Result<OAuthTokens> {
    let creds = claude_auth::load_credentials_for_account(label)?;
    Ok(OAuthTokens {
        access_token: creds.access_token,
        refresh_token: creds.refresh_token,
        expires_at: creds.expires_at,
        id_token: None,
        scopes: creds.scopes,
    })
}

#[derive(Serialize)]
struct ClaudeRefreshTokenRequest<'a> {
    grant_type: &'static str,
    refresh_token: &'a str,
    client_id: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    scope: Option<&'static str>,
}

#[derive(Deserialize)]
struct ClaudeRefreshTokenResponse {
    access_token: String,
    refresh_token: Option<String>,
    expires_in: i64,
    scope: Option<String>,
}

pub(super) fn claude_refresh_error_is_invalid_scope(err: &anyhow::Error) -> bool {
    let text = format!("{err:#}").to_ascii_lowercase();
    text.contains("invalid_scope")
        || text.contains("requested scope is invalid")
        || text.contains("scope is invalid")
}

async fn send_claude_refresh_request(
    refresh_token: &str,
    scope: Option<&'static str>,
) -> Result<ClaudeRefreshTokenResponse> {
    let payload = ClaudeRefreshTokenRequest {
        grant_type: "refresh_token",
        refresh_token,
        client_id: claude::CLIENT_ID,
        scope,
    };

    let client = crate::provider::shared_http_client();
    let resp = client
        .post(claude_token_url())
        .header("Content-Type", "application/json")
        .timeout(Duration::from_secs(CLAUDE_TOKEN_TIMEOUT_SECS))
        .json(&payload)
        .send()
        .await?;

    if !resp.status().is_success() {
        let text = resp.text().await?;
        let scope_label = scope.unwrap_or("<omitted>");
        anyhow::bail!(
            "Token refresh failed with scope '{}': {}",
            scope_label,
            text
        );
    }

    Ok(resp.json().await?)
}

pub(super) async fn request_claude_token_refresh(refresh_token: &str) -> Result<OAuthTokens> {
    let scoped_result =
        send_claude_refresh_request(refresh_token, Some(claude::REFRESH_SCOPES)).await;
    let tokens = match scoped_result {
        Ok(tokens) => tokens,
        Err(err) if claude_refresh_error_is_invalid_scope(&err) => {
            crate::logging::warn(
                "Claude token refresh rejected Claude Code scopes; retrying without an explicit scope for legacy token compatibility",
            );
            match send_claude_refresh_request(refresh_token, None).await {
                Ok(tokens) => tokens,
                Err(fallback_err) => {
                    anyhow::bail!(
                        "Claude token refresh fallback without scope failed: {fallback_err:#}; scoped refresh error: {err:#}"
                    );
                }
            }
        }
        Err(err) => return Err(err),
    };

    let expires_at = chrono::Utc::now().timestamp_millis() + (tokens.expires_in * 1000);
    let scopes = parse_oauth_scopes(tokens.scope.as_deref());
    ensure_claude_inference_scope(&scopes, "token refresh")?;
    let oauth_tokens = OAuthTokens {
        access_token: tokens.access_token,
        refresh_token: tokens
            .refresh_token
            .unwrap_or_else(|| refresh_token.to_string()),
        expires_at,
        id_token: None,
        scopes,
    };

    Ok(oauth_tokens)
}

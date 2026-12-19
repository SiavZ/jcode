// Purpose: Resolve and refresh direct access tokens, exchange API keys and derive client request identifiers.
// Invariants: Keep source-specific refresh handling and surface login failure when fallback credentials are unavailable.
// Outbound module/file tree:
// crates/jcode-base/src/auth/cursor/direct.rs
// ├── crates/jcode-base/src/auth/cursor.rs
// ├── crates/jcode-base/src/auth/refresh_state.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/util.rs
// ├── external: anyhow [runtime]
// ├── external: base64 [runtime]
// ├── external: hex [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// ├── external: sha2 [runtime]
// ├── external: std [runtime]
// └── external: uuid [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/cursor/direct.rs
// └── crates/jcode-base/src/auth/cursor.rs
use super::*;

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use reqwest::Client;

use sha2::{Digest, Sha256};

use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Deserialize)]
struct CursorRefreshResponse {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    should_logout: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CursorApiKeyExchangeResponse {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
}

#[derive(Debug, Deserialize)]
struct JwtClaims {
    exp: Option<u64>,
}

#[derive(Debug, Serialize)]
struct CursorRefreshRequest<'a> {
    grant_type: &'static str,
    client_id: &'static str,
    refresh_token: &'a str,
}

/// Resolve the best available direct-auth credentials for Cursor's native API.
pub async fn resolve_direct_tokens(client: &Client) -> Result<CursorDirectTokens> {
    // Remember why an existing login could not be used so the final error
    // explains it instead of a misleading "API key not found".
    let mut login_failure: Option<String> = None;
    if let Ok(tokens) = load_access_token_from_env_or_file() {
        if !token_is_expiring_soon(&tokens.access_token) {
            return Ok(tokens);
        }
        match tokens.refresh_token.as_deref() {
            Some(refresh_token) => match refresh_direct_access_token(client, refresh_token).await {
                Ok(refreshed) => {
                    return Ok(CursorDirectTokens {
                        source: tokens.source,
                        ..refreshed
                    });
                }
                Err(err) => login_failure = Some(format!("{err:#}")),
            },
            None => {
                login_failure = Some("access token expired and no refresh token is saved".into())
            }
        }
    }

    if find_cursor_vscdb()
        .ok()
        .map(|path| {
            crate::config::Config::external_auth_source_allowed_for_path(
                CURSOR_VSCDB_SOURCE_ID,
                &path,
            )
        })
        .unwrap_or(false)
        && let Ok(access_token) = read_vscdb_token()
    {
        let refresh_token = read_vscdb_refresh_token().ok();
        if !token_is_expiring_soon(&access_token) {
            return Ok(CursorDirectTokens {
                access_token,
                refresh_token,
                source: "cursor_vscdb",
            });
        }
        if let Some(refresh_token) = refresh_token.as_deref()
            && let Ok(refreshed) = refresh_direct_access_token(client, refresh_token).await
        {
            return Ok(CursorDirectTokens {
                source: "cursor_vscdb",
                ..refreshed
            });
        }
    }

    let api_key = match load_api_key() {
        Ok(key) => key,
        Err(err) => match login_failure {
            Some(reason) => anyhow::bail!(
                "Cursor login expired ({reason}). Run `cursor-agent login` or `/login cursor`."
            ),
            None => return Err(err),
        },
    };
    let exchanged = exchange_api_key_for_tokens(client, &api_key).await?;
    Ok(CursorDirectTokens {
        source: "cursor_api_key",
        ..exchanged
    })
}

/// Force-refresh a resolved Cursor token set, preserving the original source label.
pub async fn refresh_resolved_tokens(
    client: &Client,
    tokens: &CursorDirectTokens,
) -> Result<CursorDirectTokens> {
    let refresh_token = tokens
        .refresh_token
        .as_deref()
        .context("Cursor token was rejected and no refresh token is available")?;
    let mut refreshed = refresh_direct_access_token(client, refresh_token).await?;
    refreshed.source = tokens.source;
    if tokens.source == "cursor_auth_file" {
        let _ = save_auth_file_tokens(&refreshed);
    }
    Ok(refreshed)
}

fn save_auth_file_tokens(tokens: &CursorDirectTokens) -> Result<()> {
    let file_path = cursor_auth_file_path()?;
    if !file_path.exists()
        || !crate::config::Config::external_auth_source_allowed_for_path(
            CURSOR_AUTH_FILE_SOURCE_ID,
            &file_path,
        )
    {
        return Ok(());
    }
    let data = CursorAuthFileData {
        access_token: Some(tokens.access_token.clone()),
        refresh_token: tokens.refresh_token.clone(),
    };
    let serialized = serde_json::to_string_pretty(&data)?;
    std::fs::write(&file_path, format!("{}\n", serialized))
        .with_context(|| format!("Failed to update {}", file_path.display()))?;
    Ok(())
}

pub fn error_indicates_not_logged_in(err: &anyhow::Error) -> bool {
    let text = format!("{err:#}").to_ascii_lowercase();
    text.contains("error_not_logged_in")
        || text.contains("unauthenticated")
        || text.contains("actionrequired\":\"login")
        || text.contains("action required: login")
}

/// Build the `x-client-key` header expected by Cursor's native API.
pub fn client_key_for_access_token(access_token: &str) -> String {
    sha256_hex(access_token)
}

/// Build the `x-session-id` header expected by Cursor's native API.
pub fn session_id_for_access_token(access_token: &str) -> String {
    uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_DNS, access_token.as_bytes()).to_string()
}

/// Build the `x-cursor-checksum` header expected by Cursor's native API.
pub fn checksum_for_access_token(access_token: &str) -> String {
    let machine_id =
        read_vscdb_machine_id().unwrap_or_else(|_| sha256_hex(&format!("{access_token}machineId")));
    format!("{}{}", timestamp_header_now(), machine_id)
}

async fn refresh_direct_access_token(
    client: &Client,
    refresh_token: &str,
) -> Result<CursorDirectTokens> {
    let result: Result<CursorDirectTokens> = async {
        let request = CursorRefreshRequest {
            grant_type: "refresh_token",
            client_id: CURSOR_OAUTH_CLIENT_ID,
            refresh_token,
        };

        let response = client
            .post(format!("{CURSOR_API_BASE}/oauth/token"))
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .json(&request)
            .send()
            .await
            .context("Failed to refresh Cursor access token")?;

        if !response.status().is_success() {
            let status = response.status();
            let body = crate::util::http_error_body(response, "HTTP error").await;
            anyhow::bail!(
                "Cursor access token refresh failed ({}): {}",
                status,
                body.trim()
            );
        }

        let parsed: CursorRefreshResponse = response
            .json()
            .await
            .context("Failed to decode Cursor token refresh response")?;
        if parsed.should_logout || parsed.access_token.trim().is_empty() {
            anyhow::bail!(
                "Cursor refresh token was rejected; Cursor requested logout/login. Re-run Cursor login, then retry auth-test."
            );
        }
        Ok(CursorDirectTokens {
            access_token: parsed.access_token,
            refresh_token: parsed
                .refresh_token
                .or_else(|| Some(refresh_token.to_string())),
            source: "cursor_refresh",
        })
    }
    .await;

    // Shared recorder: a permanently rejected refresh token becomes terminal
    // so background sweeps stop retrying it; transient failures stay retryable.
    crate::auth::refresh_state::record_refresh_outcome("cursor", refresh_token, &result);

    result
}

async fn exchange_api_key_for_tokens(client: &Client, api_key: &str) -> Result<CursorDirectTokens> {
    let response = client
        .post(format!("{CURSOR_API_BASE}/auth/exchange_user_api_key"))
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .bearer_auth(api_key)
        .body("{}")
        .send()
        .await
        .context("Failed to exchange Cursor API key for access token")?;

    if !response.status().is_success() {
        let status = response.status();
        let body = crate::util::http_error_body(response, "HTTP error").await;
        anyhow::bail!(
            "Cursor API key exchange failed ({}): {}",
            status,
            body.trim()
        );
    }

    let parsed: CursorApiKeyExchangeResponse = response
        .json()
        .await
        .context("Failed to decode Cursor API key exchange response")?;
    Ok(CursorDirectTokens {
        access_token: parsed.access_token,
        refresh_token: parsed.refresh_token,
        source: "cursor_api_key",
    })
}

/// True when a Cursor JWT access token has already expired.
pub fn access_token_is_expired(token: &str) -> bool {
    let Some(exp) = token_expiry_epoch_secs(token) else {
        return false;
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    exp <= now
}

fn token_is_expiring_soon(token: &str) -> bool {
    let Some(exp) = token_expiry_epoch_secs(token) else {
        return false;
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    exp <= now.saturating_add(60)
}

fn token_expiry_epoch_secs(token: &str) -> Option<u64> {
    let payload = token.split('.').nth(1)?;
    let decoded = URL_SAFE_NO_PAD.decode(payload).ok()?;
    serde_json::from_slice::<JwtClaims>(&decoded).ok()?.exp
}

fn sha256_hex(input: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input.as_bytes());
    hex::encode(hasher.finalize())
}

fn timestamp_header_now() -> String {
    let epoch_kiloseconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() / 1_000_000)
        .unwrap_or(0);
    let mut bytes = [
        ((epoch_kiloseconds >> 40) & 0xFF) as u8,
        ((epoch_kiloseconds >> 32) & 0xFF) as u8,
        ((epoch_kiloseconds >> 24) & 0xFF) as u8,
        ((epoch_kiloseconds >> 16) & 0xFF) as u8,
        ((epoch_kiloseconds >> 8) & 0xFF) as u8,
        (epoch_kiloseconds & 0xFF) as u8,
    ];
    let mut prev = 165u8;
    for (index, byte) in bytes.iter_mut().enumerate() {
        *byte = (*byte ^ prev).wrapping_add(index as u8);
        prev = *byte;
    }
    URL_SAFE_NO_PAD.encode(bytes)
}

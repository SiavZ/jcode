// Purpose: Coordinate Google token refresh and explain expired grants for user-managed OAuth clients.
// Invariants: Use the grant's bound client when present and preserve service, tier and account metadata on refresh.
// Outbound module/file tree:
// crates/jcode-base/src/auth/google/refresh.rs
// ├── crates/jcode-base/src/auth/google.rs
// ├── crates/jcode-base/src/auth/google/setup.rs
// ├── crates/jcode-base/src/auth/google_oauth.rs
// ├── crates/jcode-base/src/auth/refresh_coordinator.rs
// ├── crates/jcode-base/src/auth/refresh_state.rs
// ├── external: anyhow [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/google/refresh.rs
// ├── crates/jcode-base/src/auth/google.rs
// └── crates/jcode-base/src/auth/google/tests.rs
use super::*;

/// Refresh Google OAuth tokens, serialized via the refresh coordinator so
/// concurrent callers do not race the token endpoint and the stored file.
pub async fn refresh_tokens(tokens: &GoogleTokens) -> Result<GoogleTokens> {
    crate::auth::refresh_coordinator::single_flight(
        "google".to_string(),
        || load_tokens().ok(),
        |stored: &GoogleTokens| !stored.is_expired(),
        {
            let observed = tokens.clone();
            move |stored: Option<GoogleTokens>| async move {
                let source = stored.unwrap_or(observed);
                refresh_tokens_uncoordinated(&source).await
            }
        },
    )
    .await
}

/// Refresh must use the client attached to this exact grant, not whichever
/// client a concurrent login selected. Unbound legacy files retain their old
/// separate-credentials fallback.
pub(super) fn credentials_for_tokens(
    tokens: &GoogleTokens,
    legacy_path: &std::path::Path,
) -> Result<GoogleCredentials> {
    match &tokens.credentials {
        Some(creds) => Ok(creds.clone()),
        None => load_legacy_credentials(legacy_path),
    }
}

async fn refresh_tokens_uncoordinated(tokens: &GoogleTokens) -> Result<GoogleTokens> {
    let result: Result<GoogleTokens> = async {
        let creds = credentials_for_tokens(tokens, &credentials_path()?)?;
        let refreshed = crate::auth::google_oauth::refresh_access_token(
            "Google",
            &creds.client_id,
            &creds.client_secret,
            &tokens.refresh_token,
            None,
        )
        .await?;

        let new_tokens = GoogleTokens {
            access_token: refreshed.access_token,
            refresh_token: refreshed.refresh_token,
            expires_at: refreshed.expires_at_ms,
            tier: tokens.tier,
            email: tokens.email.clone(),
            services: tokens.services.clone(),
            credentials: Some(creds),
        };

        save_tokens(&new_tokens)?;
        Ok(new_tokens)
    }
    .await;

    // Shared recorder: a permanently rejected refresh token becomes terminal
    // so background sweeps stop retrying it; transient failures stay retryable.
    crate::auth::refresh_state::record_refresh_outcome("google", &tokens.refresh_token, &result);

    // An expired grant on a self-made app almost always means it was left in
    // Testing mode, where Google expires logins after 7 days.
    result.map_err(|err| {
        if setup::looks_like_expired_grant(&format!("{err:#}")) {
            err.context(format!(
                "Google login expired or was revoked. {} Then run `jcode login google`. {}",
                setup::PUBLISH_APP_NOTE,
                setup::audience_url(None)
            ))
        } else {
            err
        }
    })
}

pub async fn get_valid_token() -> Result<String> {
    let tokens = load_tokens()?;
    if tokens.is_expired() {
        let new_tokens = refresh_tokens(&tokens).await?;
        Ok(new_tokens.access_token)
    } else {
        Ok(tokens.access_token)
    }
}

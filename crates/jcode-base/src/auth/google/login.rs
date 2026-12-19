// Purpose: Authorize a staged Google client, identify its granted account and commit the client and tokens together.
// Invariants: Keep the active login unchanged until exchange succeeds and persist the matching pair without another await.
// Outbound module/file tree:
// crates/jcode-base/src/auth/google/login.rs
// ├── crates/jcode-base/src/auth/google.rs
// ├── crates/jcode-base/src/auth/login_ui.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/auth/oauth.rs
// ├── crates/jcode-base/src/auth/oauth/claude_login.rs
// ├── crates/jcode-base/src/auth/oauth_callback_io.rs
// ├── crates/jcode-base/src/companion_client.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: jcode_provider_core [runtime]
// ├── external: serde [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/google/login.rs
// ├── crates/jcode-base/src/auth/google.rs
// └── crates/jcode-base/src/auth/google/tests.rs
use super::*;

pub async fn login(
    services: &[GoogleService],
    tier: GmailAccessTier,
    no_browser: bool,
) -> Result<GoogleTokens> {
    login_with_credentials(&load_credentials()?, services, tier, no_browser).await
}

/// Authorize a staged client without changing the active login until success.
pub async fn login_with_credentials(
    creds: &GoogleCredentials,
    services: &[GoogleService],
    tier: GmailAccessTier,
    no_browser: bool,
) -> Result<GoogleTokens> {
    let (verifier, challenge) = crate::auth::oauth::generate_pkce_public();
    let state = crate::auth::oauth::generate_state_public();

    let listener = crate::auth::oauth::bind_callback_listener(0).ok();
    let redirect_uri = listener
        .as_ref()
        .and_then(|listener| listener.local_addr().ok())
        .map(|addr| format!("http://127.0.0.1:{}", addr.port()))
        .unwrap_or_else(|| format!("http://127.0.0.1:{}", DEFAULT_PORT));

    let auth_url = build_auth_url(creds, services, tier, &redirect_uri, &challenge, &state);

    eprintln!("\nOpening browser for Google login...\n");
    eprintln!("If the browser didn't open, visit:\n{}\n", auth_url);
    if let Some(qr) = crate::auth::login_ui::qr_section(
        &auth_url,
        "Scan this QR on another device if this machine has no browser:",
        "    ",
        crate::auth::browser_suppressed(no_browser),
    ) {
        eprintln!("{qr}\n");
    }

    let browser_opened = if crate::auth::browser_suppressed(no_browser) {
        false
    } else {
        crate::companion_client::open_url(&auth_url)
    };

    let code = if browser_opened {
        eprintln!(
            "Waiting up to 300s for automatic callback on {}",
            redirect_uri
        );
        if let Some(listener) = listener {
            match tokio::time::timeout(
                std::time::Duration::from_secs(300),
                crate::auth::oauth::wait_for_callback_async_on_listener(listener, &state),
            )
            .await
            {
                Ok(Ok(code)) => code,
                Ok(Err(err)) => {
                    eprintln!("Automatic callback failed ({err}). Falling back to manual paste.");
                    read_manual_callback_code(&state)?
                }
                Err(_) => {
                    eprintln!("Timed out waiting for callback. Falling back to manual paste.");
                    read_manual_callback_code(&state)?
                }
            }
        } else {
            eprintln!(
                "Couldn't start a local callback listener. Finish login in any browser, then paste the full callback URL here.\n"
            );
            read_manual_callback_code(&state)?
        }
    } else {
        eprintln!(
            "Couldn't open a browser on this machine. Use the QR code above, then paste the full callback URL here.\n"
        );
        read_manual_callback_code(&state)?
    };

    eprintln!("Exchanging code for tokens...");
    persist_login(
        &tokens_path()?,
        creds,
        exchange_code(creds, &verifier, &code, &redirect_uri, services, tier),
    )
    .await
}

fn read_manual_callback_code(expected_state: &str) -> Result<String> {
    use std::io::Write;

    eprintln!("Paste the full callback URL (or query string) here:\n");
    eprint!("> ");
    std::io::stdout().flush()?;

    let mut input = String::new();
    std::io::stdin().read_line(&mut input)?;
    let trimmed = input.trim();
    if trimmed.is_empty() {
        anyhow::bail!("No callback URL entered.");
    }

    let (code, callback_state) = crate::auth::oauth::parse_callback_input_with_state(trimmed)?;
    if callback_state != expected_state {
        anyhow::bail!("OAuth state mismatch. Start login again and use the latest callback URL.");
    }
    Ok(code)
}

pub async fn exchange_callback_input(
    creds: &GoogleCredentials,
    verifier: &str,
    input: &str,
    expected_state: &str,
    redirect_uri: &str,
    services: &[GoogleService],
    tier: GmailAccessTier,
) -> Result<GoogleTokens> {
    let (code, callback_state) = crate::auth::oauth::parse_callback_input_with_state(input)?;
    if callback_state != expected_state {
        anyhow::bail!("OAuth state mismatch. Start login again and use the latest callback URL.");
    }
    persist_login(
        &tokens_path()?,
        creds,
        exchange_code(creds, verifier, &code, redirect_uri, services, tier),
    )
    .await
}

#[cfg(any(test, feature = "test-support"))]
tokio::task_local! {
    static TEST_TOKEN_EXCHANGE: (
        GoogleCredentials,
        std::result::Result<GoogleTokens, String>,
    );
}

/// Run a synthetic token endpoint response in this task only. The expected
/// client assertion catches accidental use of an old grant's bound client.
/// No endpoint override or global transport state exists in production.
#[cfg(any(test, feature = "test-support"))]
pub async fn with_test_token_exchange<F: std::future::Future>(
    expected_client: GoogleCredentials,
    response: std::result::Result<GoogleTokens, String>,
    future: F,
) -> F::Output {
    TEST_TOKEN_EXCHANGE
        .scope((expected_client, response), future)
        .await
}

async fn exchange_code(
    creds: &GoogleCredentials,
    verifier: &str,
    code: &str,
    redirect_uri: &str,
    services: &[GoogleService],
    tier: GmailAccessTier,
) -> Result<GoogleTokens> {
    #[cfg(any(test, feature = "test-support"))]
    if let Ok((expected_client, response)) = TEST_TOKEN_EXCHANGE.try_with(Clone::clone) {
        anyhow::ensure!(
            creds == &expected_client,
            "Unexpected synthetic Google OAuth client"
        );
        return response.map_err(anyhow::Error::msg);
    }

    let client = crate::provider::shared_http_client();
    let resp = client
        .post(TOKEN_URL)
        .form(&[
            ("grant_type", "authorization_code"),
            ("client_id", &creds.client_id),
            ("client_secret", &creds.client_secret),
            ("code", code),
            ("code_verifier", verifier),
            ("redirect_uri", redirect_uri),
        ])
        .send()
        .await?;

    if !resp.status().is_success() {
        let text = resp.text().await?;
        anyhow::bail!("Google token exchange failed: {}", text);
    }

    #[derive(Deserialize)]
    struct TokenResponse {
        access_token: String,
        refresh_token: Option<String>,
        expires_in: i64,
        #[serde(default)]
        scope: Option<String>,
    }

    let token_resp: TokenResponse = resp.json().await?;
    let expires_at = chrono::Utc::now().timestamp_millis() + (token_resp.expires_in * 1000);

    let refresh_token = token_resp.refresh_token.ok_or_else(|| {
        anyhow::anyhow!("No refresh token received. Try revoking access at https://myaccount.google.com/permissions and logging in again.")
    })?;

    // Google lets users untick individual scopes on the consent screen, so
    // record only the services whose scopes were actually granted.
    let services = match token_resp.scope.as_deref() {
        Some(granted) => granted_services(services, tier, granted),
        None => normalize_services(services.to_vec()),
    };
    if services.is_empty() {
        anyhow::bail!(
            "Google login did not grant access to any requested service. Run the login again and allow the requested permissions."
        );
    }

    let email = fetch_email(&token_resp.access_token, &services).await.ok();

    let tokens = GoogleTokens {
        access_token: token_resp.access_token,
        refresh_token,
        expires_at,
        tier,
        email,
        services,
        credentials: None,
    };

    Ok(tokens)
}

/// No active file is touched while the exchange is pending, fails, or is
/// cancelled. Once it succeeds there is no further await before the atomic
/// write of the matching client and token pair.
pub(super) async fn persist_login(
    path: &std::path::Path,
    creds: &GoogleCredentials,
    exchange: impl std::future::Future<Output = Result<GoogleTokens>>,
) -> Result<GoogleTokens> {
    let mut tokens = exchange.await?;
    tokens.credentials = Some(creds.clone());
    crate::storage::write_json_secret(path, &tokens)?;
    Ok(tokens)
}

async fn fetch_email(access_token: &str, services: &[GoogleService]) -> Result<String> {
    if services.contains(&GoogleService::Gmail) {
        return fetch_gmail_email(access_token).await;
    }
    fetch_primary_calendar_id(access_token).await
}

/// The primary calendar's id is the account's email address.
async fn fetch_primary_calendar_id(access_token: &str) -> Result<String> {
    let client = crate::provider::shared_http_client();
    let resp = client
        .get("https://www.googleapis.com/calendar/v3/users/me/calendarList/primary")
        .bearer_auth(access_token)
        .send()
        .await?;
    if !resp.status().is_success() {
        anyhow::bail!("Failed to fetch primary calendar");
    }
    #[derive(Deserialize)]
    struct Entry {
        id: String,
    }
    Ok(resp.json::<Entry>().await?.id)
}

async fn fetch_gmail_email(access_token: &str) -> Result<String> {
    let client = crate::provider::shared_http_client();
    let resp = client
        .get("https://gmail.googleapis.com/gmail/v1/users/me/profile")
        .bearer_auth(access_token)
        .send()
        .await?;

    if !resp.status().is_success() {
        anyhow::bail!("Failed to fetch Gmail profile");
    }

    #[derive(Deserialize)]
    struct Profile {
        #[serde(rename = "emailAddress")]
        email_address: String,
    }

    let profile: Profile = resp.json().await?;
    Ok(profile.email_address)
}

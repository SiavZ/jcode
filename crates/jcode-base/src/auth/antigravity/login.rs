// Purpose: Build the loopback redirect and exchange an automatic or manually supplied callback for a saved grant.
// Invariants: Check callback state when supplied and tie the exchange to the original verifier and redirect URI.
// Outbound module/file tree:
// crates/jcode-base/src/auth/antigravity/login.rs
// ├── crates/jcode-base/src/auth/antigravity.rs
// ├── crates/jcode-base/src/auth/login_ui.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/auth/oauth.rs
// ├── crates/jcode-base/src/auth/oauth/claude_login.rs
// ├── crates/jcode-base/src/auth/oauth_callback_io.rs
// ├── crates/jcode-base/src/companion_client.rs
// ├── crates/jcode-base/src/util.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: jcode_provider_core [runtime]
// ├── external: reqwest [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// └── external: urlencoding [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/antigravity/login.rs
// ├── crates/jcode-base/src/auth/antigravity.rs
// └── crates/jcode-base/src/auth/antigravity/tests.rs
use super::*;

use std::io::{self, IsTerminal, Write};

pub async fn login(no_browser: bool) -> Result<AntigravityTokens> {
    let (verifier, challenge) = crate::auth::oauth::generate_pkce_public();
    let state = crate::auth::oauth::generate_state_public();
    let redirect_uri = redirect_uri(DEFAULT_PORT);
    let auth_url = build_auth_url(&redirect_uri, &challenge, &state)?;

    if !crate::auth::browser_suppressed(no_browser)
        && let Ok(listener) = crate::auth::oauth::bind_callback_listener(DEFAULT_PORT)
    {
        eprintln!("\nOpening browser for Antigravity login...\n");
        eprintln!("If the browser didn't open, visit:\n{}\n", auth_url);
        if let Some(qr) = crate::auth::login_ui::qr_section(
            &auth_url,
            "Scan this QR on another device if this machine has no browser:",
            "    ",
            crate::auth::browser_suppressed(no_browser),
        ) {
            eprintln!("{qr}\n");
        }

        let browser_opened = crate::companion_client::open_url(&auth_url);
        if browser_opened {
            eprintln!(
                "Waiting up to 300s for automatic callback on {}",
                redirect_uri
            );
            eprintln!(
                "If the browser lands on a loopback error page instead of returning to jcode, copy the full URL from the address bar and re-run with `--no-browser` to paste it manually."
            );
            match tokio::time::timeout(
                std::time::Duration::from_secs(300),
                crate::auth::oauth::wait_for_callback_async_on_listener(listener, &state),
            )
            .await
            {
                Ok(Ok(code)) => {
                    return exchange_callback_code(&code, &verifier, &redirect_uri).await;
                }
                Ok(Err(err)) => {
                    eprintln!(
                        "Automatic callback failed ({err}). Falling back to manual callback paste."
                    );
                }
                Err(_) => {
                    eprintln!(
                        "Timed out waiting for callback. Falling back to manual callback paste."
                    );
                }
            }
        } else {
            eprintln!(
                "Couldn't open a browser on this machine. Falling back to manual callback paste.\n"
            );
        }
    }

    manual_login(&verifier, &state, &redirect_uri, &auth_url, no_browser).await
}

async fn manual_login(
    verifier: &str,
    expected_state: &str,
    redirect_uri: &str,
    auth_url: &str,
    no_browser: bool,
) -> Result<AntigravityTokens> {
    if !io::stdin().is_terminal() {
        anyhow::bail!(
            "Antigravity login needs an interactive terminal for manual callback entry. Re-run in an interactive terminal."
        );
    }

    eprintln!("\nManual Antigravity auth required.\n");
    eprintln!("Open this URL in your browser:\n\n{}\n", auth_url);
    if let Some(qr) = crate::auth::login_ui::qr_section(
        auth_url,
        "Scan this QR on another device if needed:",
        "    ",
        crate::auth::browser_suppressed(no_browser),
    ) {
        eprintln!("{qr}\n");
    }
    if !crate::auth::browser_suppressed(no_browser) {
        let _ = crate::companion_client::open_url(auth_url);
    }
    eprintln!(
        "After approving access, paste the full callback URL (or query string) here so jcode can verify the login state.\n"
    );
    eprintln!(
        "If the browser shows a local callback error, copy the full URL from the address bar before closing the tab.\n"
    );
    eprint!("Callback URL: ");
    io::stdout().flush()?;
    let input = crate::auth::login_ui::read_secret_line()?;
    if input.trim().is_empty() {
        anyhow::bail!("No callback URL provided.");
    }

    exchange_callback_input(verifier, &input, Some(expected_state), redirect_uri).await
}

pub async fn exchange_callback_input(
    verifier: &str,
    input: &str,
    expected_state: Option<&str>,
    redirect_uri: &str,
) -> Result<AntigravityTokens> {
    let code = if let Some(expected_state) = expected_state {
        let (code, callback_state) = crate::auth::oauth::parse_callback_input_with_state(input)?;
        if callback_state != expected_state {
            anyhow::bail!(
                "OAuth state mismatch. Start Antigravity login again and use the latest callback URL."
            );
        }
        code
    } else {
        input.trim().to_string()
    };

    let tokens = exchange_authorization_code(&code, verifier, redirect_uri).await?;
    save_tokens(&tokens)?;
    Ok(tokens)
}

pub async fn exchange_callback_code(
    code: &str,
    verifier: &str,
    redirect_uri: &str,
) -> Result<AntigravityTokens> {
    let tokens = exchange_authorization_code(code, verifier, redirect_uri).await?;
    save_tokens(&tokens)?;
    Ok(tokens)
}

async fn exchange_authorization_code(
    code: &str,
    verifier: &str,
    redirect_uri: &str,
) -> Result<AntigravityTokens> {
    let client = crate::provider::shared_http_client();
    let client_id = antigravity_client_id();
    let client_secret = antigravity_client_secret();
    let resp = client
        .post(GOOGLE_TOKEN_URL)
        .header(reqwest::header::USER_AGENT, GOOGLE_OAUTH_USER_AGENT)
        .form(&vec![
            ("grant_type", "authorization_code".to_string()),
            ("client_id", client_id),
            ("client_secret", client_secret),
            ("code", code.trim().to_string()),
            ("code_verifier", verifier.to_string()),
            ("redirect_uri", redirect_uri.to_string()),
        ])
        .send()
        .await
        .context("Failed to exchange Antigravity authorization code")?;

    if !resp.status().is_success() {
        let body = crate::util::http_error_body(resp, "HTTP error").await;
        anyhow::bail!("Antigravity token exchange failed: {}", body.trim());
    }

    let token_resp: GoogleTokenResponse = resp
        .json()
        .await
        .context("Failed to parse Antigravity token exchange response")?;

    let refresh_token = token_resp.refresh_token.ok_or_else(|| {
        anyhow::anyhow!(
            "No refresh token received. Revoke access at https://myaccount.google.com/permissions and try again."
        )
    })?;

    let email = fetch_email(&token_resp.access_token).await.ok();
    let project_id = fetch_project_id(&token_resp.access_token).await.ok();

    Ok(AntigravityTokens {
        access_token: token_resp.access_token,
        refresh_token,
        expires_at: chrono::Utc::now().timestamp_millis() + (token_resp.expires_in * 1000),
        email,
        project_id,
    })
}

pub fn build_auth_url(redirect_uri: &str, challenge: &str, state: &str) -> Result<String> {
    let scope = ANTIGRAVITY_SCOPES.join(" ");
    let client_id = antigravity_client_id();
    Ok(format!(
        "{base}?response_type=code&client_id={client_id}&redirect_uri={redirect_uri}&scope={scope}&code_challenge={challenge}&code_challenge_method=S256&state={state}&access_type=offline&prompt=consent",
        base = GOOGLE_AUTHORIZE_URL,
        client_id = urlencoding::encode(&client_id),
        redirect_uri = urlencoding::encode(redirect_uri),
        scope = urlencoding::encode(&scope),
        challenge = urlencoding::encode(challenge),
        state = urlencoding::encode(state),
    ))
}

pub fn redirect_uri(port: u16) -> String {
    format!("http://{LOOPBACK_HOST}:{port}{REDIRECT_PATH}")
}

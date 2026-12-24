// Purpose: Build web and manual authorization URLs, validate callbacks and exchange the code for saved Gemini tokens.
// Invariants: Validate state on callback input and send the verifier only for flows that supplied one.
// Outbound module/file tree:
// crates/jcode-base/src/auth/gemini/login.rs
// ├── crates/jcode-base/src/auth/gemini.rs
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
// crates/jcode-base/src/auth/gemini/login.rs
// ├── crates/jcode-base/src/auth/gemini.rs
// ├── crates/jcode-base/src/auth/gemini_tests.rs
// └── src/cli/login/gemini.rs
use super::*;

use std::io::{self, IsTerminal, Write};

pub async fn login(no_browser: bool) -> Result<GeminiTokens> {
    let (verifier, challenge) = crate::auth::oauth::generate_pkce_public();
    let state = crate::auth::oauth::generate_state_public();

    if !crate::auth::browser_suppressed(no_browser)
        && let Ok(listener) = crate::auth::oauth::bind_callback_listener(0)
    {
        let port = listener.local_addr()?.port();
        let redirect_uri = format!("http://127.0.0.1:{port}/oauth2callback");
        let auth_url = build_web_auth_url(&redirect_uri, &challenge, &state)?;

        eprintln!("\nOpening browser for Gemini login...\n");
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
                "If the page says sign-in succeeded but jcode does not continue within a few seconds, press Ctrl+C and retry with `--no-browser` to use the manual code flow."
            );
            match tokio::time::timeout(
                std::time::Duration::from_secs(300),
                crate::auth::oauth::wait_for_callback_async_on_listener(listener, &state),
            )
            .await
            {
                Ok(Ok(code)) => {
                    let tokens = exchange_authorization_code(&code, Some(&verifier), &redirect_uri)
                        .await
                        .context("Gemini token exchange failed")?;
                    save_tokens(&tokens)?;
                    return Ok(tokens);
                }
                Ok(Err(err)) => {
                    eprintln!(
                        "Automatic callback failed ({err}). Falling back to manual auth code entry."
                    );
                }
                Err(_) => {
                    eprintln!(
                        "Timed out waiting for callback. Falling back to manual auth code entry."
                    );
                }
            }
        } else {
            eprintln!(
                "Couldn't open a browser on this machine. Falling back to manual auth code entry.\n"
            );
        }
    }

    manual_login(&verifier, &challenge, &state, no_browser).await
}

async fn manual_login(
    verifier: &str,
    challenge: &str,
    state: &str,
    no_browser: bool,
) -> Result<GeminiTokens> {
    if !io::stdin().is_terminal() {
        anyhow::bail!(
            "Gemini login needs an interactive terminal for manual code entry. Re-run in an interactive terminal."
        );
    }

    let auth_url = build_manual_auth_url(GEMINI_MANUAL_REDIRECT_URI, challenge, state)?;
    eprintln!("\nManual Gemini auth required.\n");
    eprintln!("Open this URL in your browser:\n\n{}\n", auth_url);
    if let Some(qr) = crate::auth::login_ui::qr_section(
        &auth_url,
        "Scan this QR on another device if needed:",
        "    ",
        crate::auth::browser_suppressed(no_browser),
    ) {
        eprintln!("{qr}\n");
    }
    if !crate::auth::browser_suppressed(no_browser) {
        let _ = crate::companion_client::open_url(&auth_url);
    }
    eprintln!("After approving access, Google will show an authorization code. Paste it below.\n");
    eprint!("Authorization code: ");
    io::stdout().flush()?;
    let code = crate::auth::login_ui::read_secret_line()?;
    if code.trim().is_empty() {
        anyhow::bail!("No authorization code provided.");
    }

    let tokens = exchange_authorization_code(&code, Some(verifier), GEMINI_MANUAL_REDIRECT_URI)
        .await
        .context("Gemini token exchange failed")?;
    save_tokens(&tokens)?;
    Ok(tokens)
}

pub async fn exchange_callback_input(
    verifier: &str,
    input: &str,
    expected_state: Option<&str>,
    redirect_uri: &str,
) -> Result<GeminiTokens> {
    let code = resolve_callback_or_manual_code(input, expected_state)?;

    let tokens = exchange_authorization_code(&code, Some(verifier), redirect_uri).await?;
    save_tokens(&tokens)?;
    Ok(tokens)
}

pub(super) fn resolve_callback_or_manual_code(
    input: &str,
    expected_state: Option<&str>,
) -> Result<String> {
    let trimmed = input.trim();
    if let Some(expected_state) = expected_state
        && looks_like_callback_input(trimmed)
    {
        let (code, callback_state) = crate::auth::oauth::parse_callback_input_with_state(trimmed)?;
        if callback_state != expected_state {
            anyhow::bail!(
                "OAuth state mismatch. Start Gemini login again and use the latest callback URL."
            );
        }
        return Ok(code);
    }

    Ok(trimmed.to_string())
}

fn looks_like_callback_input(input: &str) -> bool {
    let input = input.trim();
    input.starts_with("http://")
        || input.starts_with("https://")
        || input.starts_with('?')
        || input.contains("code=")
        || input.contains("state=")
}

pub async fn exchange_callback_code(
    code: &str,
    verifier: &str,
    redirect_uri: &str,
) -> Result<GeminiTokens> {
    let tokens = exchange_authorization_code(code, Some(verifier), redirect_uri).await?;
    save_tokens(&tokens)?;
    Ok(tokens)
}

pub(super) fn authorization_code_request(
    client: &reqwest::Client,
    client_id: String,
    client_secret: String,
    code: &str,
    verifier: Option<&str>,
    redirect_uri: &str,
) -> reqwest::RequestBuilder {
    let mut form = vec![
        ("grant_type", "authorization_code".to_string()),
        ("client_id", client_id),
        ("client_secret", client_secret),
        ("code", code.trim().to_string()),
        ("redirect_uri", redirect_uri.to_string()),
    ];
    if let Some(verifier) = verifier {
        form.push(("code_verifier", verifier.to_string()));
    }
    let request = client.post(GOOGLE_TOKEN_URL).form(&form);
    // reqwest serializes the form eagerly. Release its owned source strings
    // before the request can wait on network I/O.
    drop(form);
    request
}

async fn exchange_authorization_code(
    code: &str,
    verifier: Option<&str>,
    redirect_uri: &str,
) -> Result<GeminiTokens> {
    let client = crate::provider::shared_http_client();
    let resp = authorization_code_request(
        &client,
        gemini_client_id(),
        gemini_client_secret(),
        code,
        verifier,
        redirect_uri,
    )
    .send()
    .await
    .context("Failed to exchange Gemini authorization code")?;

    if !resp.status().is_success() {
        let body = crate::util::http_error_body(resp, "HTTP error").await;
        anyhow::bail!("Gemini token exchange failed: {}", body.trim());
    }

    let token_resp: GoogleTokenResponse = resp
        .json()
        .await
        .context("Failed to parse Gemini token exchange response")?;

    let refresh_token = token_resp.refresh_token.ok_or_else(|| {
        anyhow::anyhow!(
            "No refresh token received. Revoke access at https://myaccount.google.com/permissions and try again."
        )
    })?;

    let email = fetch_email(&token_resp.access_token).await.ok();
    Ok(GeminiTokens {
        access_token: token_resp.access_token,
        refresh_token,
        expires_at: chrono::Utc::now().timestamp_millis() + (token_resp.expires_in * 1000),
        email,
    })
}

pub async fn fetch_email(access_token: &str) -> Result<String> {
    let client = crate::provider::shared_http_client();
    let resp = client
        .get(GOOGLE_USERINFO_URL)
        .bearer_auth(access_token)
        .send()
        .await
        .context("Failed to fetch Gemini Google profile")?;

    if !resp.status().is_success() {
        let body = crate::util::http_error_body(resp, "HTTP error").await;
        anyhow::bail!("Failed to fetch Gemini Google profile: {}", body.trim());
    }

    let profile: GoogleUserInfo = resp
        .json()
        .await
        .context("Failed to parse Gemini Google profile")?;
    profile
        .email
        .filter(|email| !email.trim().is_empty())
        .ok_or_else(|| anyhow::anyhow!("Google profile did not include an email address"))
}

pub fn build_web_auth_url(redirect_uri: &str, challenge: &str, state: &str) -> Result<String> {
    let scope = GEMINI_SCOPES.join(" ");
    let client_id = gemini_client_id();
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

pub fn build_manual_auth_url(redirect_uri: &str, challenge: &str, state: &str) -> Result<String> {
    let scope = GEMINI_SCOPES.join(" ");
    let client_id = gemini_client_id();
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

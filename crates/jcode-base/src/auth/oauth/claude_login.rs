// Purpose: Construct Claude authorization URLs, read callbacks or pasted codes and exchange them for OAuth tokens.
// Invariants: Check supplied state before exchange, recognize manual redirect variants and require inference permission whenever scopes are returned.
// Outbound module/file tree:
// crates/jcode-base/src/auth/oauth/claude_login.rs
// ├── crates/jcode-base/src/auth/login_ui.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/auth/oauth.rs
// ├── crates/jcode-base/src/auth/oauth/claude_tokens.rs
// ├── crates/jcode-base/src/auth/oauth/types.rs
// ├── crates/jcode-base/src/auth/oauth_callback_io.rs
// ├── crates/jcode-base/src/companion_client.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// ├── external: url [runtime]
// └── external: urlencoding [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/oauth/claude_login.rs
// ├── crates/jcode-base/src/auth/antigravity/login.rs
// ├── crates/jcode-base/src/auth/gemini/login.rs
// ├── crates/jcode-base/src/auth/google/login.rs
// ├── crates/jcode-base/src/auth/oauth.rs
// ├── crates/jcode-base/src/auth/oauth/openai_login_helpers.rs
// ├── crates/jcode-base/src/auth/oauth_tests/flow.rs
// └── crates/jcode-base/src/auth/oauth_tests/flow/exchange.rs
use super::claude_tokens::{ensure_claude_inference_scope, parse_oauth_scopes};
use super::*;

/// Perform OAuth login for Claude
pub async fn login_claude(no_browser: bool) -> Result<OAuthTokens> {
    let (verifier, challenge) = generate_pkce();
    if let Ok(code) = jcode_env::var("JCODE_CLAUDE_AUTH_CODE") {
        let trimmed = code.trim();
        if trimmed.is_empty() {
            anyhow::bail!("JCODE_CLAUDE_AUTH_CODE is set but empty");
        }
        eprintln!("Exchanging code for tokens...");
        return exchange_claude_code(&verifier, trimmed, claude::REDIRECT_URI).await;
    }

    if !std::io::stdin().is_terminal() {
        anyhow::bail!(
            "Claude login needs an authorization code from stdin. Re-run in an interactive terminal, or set JCODE_CLAUDE_AUTH_CODE."
        );
    }

    // Try local callback first for a fully automatic flow.
    if let Ok(listener) = bind_callback_listener(0) {
        let port = listener.local_addr()?.port();

        let redirect_uri = format!("http://localhost:{}/callback", port);
        let auth_url = claude_auth_url(&redirect_uri, &challenge, &verifier);
        let manual_auth_url = claude_auth_url(claude::REDIRECT_URI, &challenge, &verifier);

        eprintln!("\nOpen this URL in your browser:\n");
        eprintln!("{}\n", auth_url);
        if let Some(qr) = crate::auth::login_ui::qr_section(
            &manual_auth_url,
            "No browser on this machine? Scan this QR on another device, finish login there, then paste the full callback URL back here:",
            "    ",
            crate::auth::browser_suppressed(no_browser),
        ) {
            eprintln!("{qr}\n");
        }
        eprintln!("Opening browser for Claude login...\n");
        let browser_opened = if crate::auth::browser_suppressed(no_browser) {
            false
        } else {
            crate::companion_client::open_url(&auth_url)
        };
        if browser_opened {
            eprintln!(
                "Waiting up to 120s for automatic callback on {}",
                redirect_uri
            );
        } else {
            eprintln!(
                "Couldn't open a browser on this machine. Use the QR code or manual URL above, then paste the callback URL here.\n"
            );
        }

        if browser_opened {
            match tokio::time::timeout(
                std::time::Duration::from_secs(120),
                wait_for_callback_async_on_listener(listener, &verifier),
            )
            .await
            {
                Ok(Ok(code)) => {
                    eprintln!("Received callback. Exchanging code for tokens...");
                    return exchange_claude_code(&verifier, &code, &redirect_uri).await;
                }
                Ok(Err(err)) => {
                    eprintln!(
                        "Automatic callback failed ({err}). Falling back to manual code paste."
                    );
                }
                Err(_) => {
                    eprintln!("Timed out waiting for callback. Falling back to manual code paste.");
                }
            }
        }

        eprintln!("Paste the authorization code (or callback URL) here:\n");
        eprint!("> ");
        std::io::stdout().flush()?;
        let mut input = String::new();
        std::io::stdin().read_line(&mut input)?;
        let trimmed = input.trim();
        if trimmed.is_empty() {
            anyhow::bail!("No authorization code entered.");
        }
        eprintln!("Exchanging code for tokens...");
        let selected_redirect_uri = claude_redirect_uri_for_input(trimmed, &redirect_uri);
        return exchange_claude_code(&verifier, trimmed, &selected_redirect_uri).await;
    }

    // Last-resort manual flow if localhost callback binding is unavailable.
    let auth_url = claude_auth_url(claude::REDIRECT_URI, &challenge, &verifier);

    eprintln!("\nOpen this URL in your browser:\n");
    eprintln!("{}\n", auth_url);
    if let Some(qr) = crate::auth::login_ui::qr_section(
        &auth_url,
        "Scan this QR on another device if this machine has no browser:",
        "    ",
        crate::auth::browser_suppressed(no_browser),
    ) {
        eprintln!("{qr}\n");
    }
    eprintln!("Opening browser for Claude login...\n");
    if !crate::auth::browser_suppressed(no_browser) {
        let _ = crate::companion_client::open_url(&auth_url);
    }
    eprintln!("After logging in, copy and paste the callback URL or code here:\n");
    eprint!("> ");
    std::io::stdout().flush()?;

    let mut input = String::new();
    std::io::stdin().read_line(&mut input)?;
    let trimmed = input.trim();
    if trimmed.is_empty() {
        anyhow::bail!("No authorization code entered.");
    }

    eprintln!("Exchanging code for tokens...");
    exchange_claude_code(&verifier, trimmed, claude::REDIRECT_URI).await
}

pub fn claude_auth_url(redirect_uri: &str, challenge: &str, state: &str) -> String {
    format!(
        "{}?code=true&client_id={}&response_type=code&redirect_uri={}&scope={}&code_challenge={}&code_challenge_method=S256&state={}",
        claude::AUTHORIZE_URL,
        claude::CLIENT_ID,
        urlencoding::encode(redirect_uri),
        urlencoding::encode(claude::SCOPES),
        challenge,
        state
    )
}

/// Parse Claude auth input.
///
/// Accepted formats:
/// - plain code (`abc123`)
/// - URL/query with `code=`
/// - `code#state` (OpenCode-style)
pub(super) fn parse_claude_code_input(input: &str) -> Result<(String, Option<String>)> {
    let trimmed = input.trim();

    let (raw_code, state_from_query) = if trimmed.contains("code=") {
        let url = url::Url::parse(trimmed)
            .or_else(|_| url::Url::parse(&format!("https://example.com?{}", trimmed)))?;
        let code = url
            .query_pairs()
            .find(|(k, _)| k == "code")
            .map(|(_, v)| v.to_string())
            .ok_or_else(|| anyhow::anyhow!("No code found in URL"))?;
        let state = url
            .query_pairs()
            .find(|(k, _)| k == "state")
            .map(|(_, v)| v.to_string());
        (code, state)
    } else {
        (trimmed.to_string(), None)
    };

    let (code, state) = if raw_code.contains('#') {
        let parts: Vec<&str> = raw_code.splitn(2, '#').collect();
        (parts[0].to_string(), Some(parts[1].to_string()))
    } else {
        (raw_code, state_from_query)
    };

    if code.trim().is_empty() {
        anyhow::bail!("No authorization code provided");
    }

    Ok((code, state))
}

pub fn claude_redirect_uri_for_input(input: &str, fallback_redirect_uri: &str) -> String {
    let trimmed = input.trim();
    let Ok(url) = url::Url::parse(trimmed) else {
        return fallback_redirect_uri.to_string();
    };

    let matches_manual = [claude::REDIRECT_URI, claude::LEGACY_REDIRECT_URI]
        .iter()
        .filter_map(|candidate| url::Url::parse(candidate).ok())
        .any(|expected_manual| {
            url.scheme() == expected_manual.scheme()
                && url.host_str() == expected_manual.host_str()
                && url.path() == expected_manual.path()
        });

    if matches_manual {
        claude::REDIRECT_URI.to_string()
    } else {
        fallback_redirect_uri.to_string()
    }
}

pub fn parse_callback_input_with_state(input: &str) -> Result<(String, String)> {
    let (code, state) = parse_claude_code_input(input)?;
    let state = state
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| {
            anyhow::anyhow!(
                "Please paste the full callback URL or query string so jcode can verify the login state."
            )
        })?;
    Ok((code, state))
}

fn looks_like_cloudflare_challenge(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("cf-challenge")
        || lower.contains("cloudflare")
        || lower.contains("just a moment")
        || lower.contains("/cdn-cgi/challenge-platform")
}

pub(super) async fn exchange_claude_code_at_url(
    token_url: &str,
    verifier: &str,
    input: &str,
    redirect_uri: &str,
) -> Result<OAuthTokens> {
    let (code, state_from_callback) = parse_claude_code_input(input)?;
    // Anthropic's token endpoint expects `state`.
    // We bind state to the PKCE verifier in the auth URL; if callback input
    // includes a non-empty state, it must match to avoid CSRF or stale-code mixups.
    let state = match state_from_callback.as_deref().filter(|s| !s.is_empty()) {
        Some(callback_state) if callback_state != verifier => {
            anyhow::bail!(
                "OAuth state mismatch. Start login again and use the latest callback/code."
            )
        }
        Some(callback_state) => callback_state.to_string(),
        None => verifier.to_string(),
    };

    #[derive(Serialize)]
    struct ClaudeAuthorizationCodeRequest<'a> {
        grant_type: &'static str,
        code: &'a str,
        redirect_uri: &'a str,
        client_id: &'static str,
        code_verifier: &'a str,
        state: &'a str,
    }

    let payload = ClaudeAuthorizationCodeRequest {
        grant_type: "authorization_code",
        code: code.as_str(),
        redirect_uri,
        client_id: claude::CLIENT_ID,
        code_verifier: verifier,
        state: state.as_str(),
    };

    let client = crate::provider::shared_http_client();
    let resp = client
        .post(token_url)
        .header("Content-Type", "application/json")
        .timeout(Duration::from_secs(CLAUDE_TOKEN_TIMEOUT_SECS))
        .json(&payload)
        .send()
        .await?;

    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await?;
        if status == reqwest::StatusCode::FORBIDDEN && looks_like_cloudflare_challenge(&text) {
            anyhow::bail!(
                "Token exchange was blocked by Cloudflare before Anthropic returned OAuth tokens. jcode now matches Claude Code's JSON token exchange, but this network/IP is still being challenged. Switch VPN exit IP or network, then retry with `jcode login --provider claude --no-browser` and paste the callback URL."
            );
        }
        anyhow::bail!("Token exchange failed (HTTP {}): {}", status, text);
    }

    #[derive(Deserialize)]
    struct TokenResponse {
        access_token: String,
        refresh_token: String,
        expires_in: i64,
        id_token: Option<String>,
        scope: Option<String>,
    }

    let tokens: TokenResponse = resp.json().await?;
    let expires_at = chrono::Utc::now().timestamp_millis() + (tokens.expires_in * 1000);
    let scopes = parse_oauth_scopes(tokens.scope.as_deref());
    ensure_claude_inference_scope(&scopes, "token exchange")?;

    Ok(OAuthTokens {
        access_token: tokens.access_token,
        refresh_token: tokens.refresh_token,
        expires_at,
        id_token: tokens.id_token,
        scopes,
    })
}

/// Exchange a Claude authorization code for OAuth tokens.
///
/// `input` can be a plain code, a URL/query containing `code=`, or `code#state`.
pub async fn exchange_claude_code(
    verifier: &str,
    input: &str,
    redirect_uri: &str,
) -> Result<OAuthTokens> {
    exchange_claude_code_at_url(&claude_token_url(), verifier, input, redirect_uri).await
}

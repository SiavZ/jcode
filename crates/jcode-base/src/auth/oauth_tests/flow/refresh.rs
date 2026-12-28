// Purpose: Exercise refresh requests against strict JSON handlers and verify response decoding and wire formats.
// Invariants: Keep optional ID tokens optional, calculate future expiry and preserve provider-specific content types and special characters.
// Outbound module/file tree:
// crates/jcode-base/src/auth/oauth_tests/flow/refresh.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/oauth.rs
// ├── crates/jcode-base/src/auth/oauth/claude_profile.rs
// ├── crates/jcode-base/src/auth/oauth_tests/flow.rs
// ├── crates/jcode-base/src/auth/oauth_tests/mod.rs
// ├── crates/jcode-base/src/auth/oauth_tests/request_helpers.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [test]
// ├── external: chrono [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

// ========================
// Mock server integration: Claude refresh
// ========================

#[tokio::test]
async fn claude_refresh_mock_server_receives_json() -> Result<()> {
    let success_body = serde_json::json!({
        "access_token": "at_refreshed",
        "refresh_token": "rt_refreshed",
        "expires_in": 7200
    })
    .to_string();
    let (port, handle) = mock_token_server(200, &success_body).await;

    let url = format!("http://127.0.0.1:{}/v1/oauth/token", port);
    let result = refresh_tokens_at_url(&url, "old_refresh_token").await?;

    assert_eq!(result.access_token, "at_refreshed");
    assert_eq!(result.refresh_token, "rt_refreshed");

    let (method, _path, headers, body) = handle.await.map_err(|e| anyhow!(e))?;
    assert_eq!(method, "POST");
    assert_eq!(
        headers
            .get("content-type")
            .map(String::as_str)
            .ok_or_else(|| anyhow!("missing content-type header"))?,
        "application/json"
    );
    let body: serde_json::Value = serde_json::from_str(&body)?;
    assert_eq!(require_json_str(&body, "grant_type")?, "refresh_token");
    assert_eq!(
        require_json_str(&body, "refresh_token")?,
        "old_refresh_token"
    );
    assert_eq!(require_json_str(&body, "client_id")?, claude::CLIENT_ID);
    assert_eq!(require_json_str(&body, "scope")?, claude::REFRESH_SCOPES);
    Ok(())
}

#[tokio::test]
async fn claude_refresh_mock_server_error_propagates() -> Result<()> {
    let error_body = r#"{"error":"invalid_grant"}"#;
    let (port, _handle) = mock_token_server(400, error_body).await;

    let url = format!("http://127.0.0.1:{}/v1/oauth/token", port);
    let result = refresh_tokens_at_url(&url, "expired_token").await;
    assert!(result.is_err());
    assert!(
        result
            .unwrap_err()
            .to_string()
            .contains("Token refresh failed")
    );
    Ok(())
}

// ========================
// Regression: Claude Code now sends JSON token exchange bodies
// ========================

#[tokio::test]
async fn claude_json_body_accepted_by_strict_server() -> Result<()> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| anyhow!(e))?;
    let port = listener.local_addr().map_err(|e| anyhow!(e))?.port();

    let handle = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.map_err(|e| anyhow!(e))?;
        use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
        let (reader, mut writer) = stream.into_split();
        let mut reader = BufReader::new(reader);

        let mut request_line = String::new();
        reader
            .read_line(&mut request_line)
            .await
            .map_err(|e| anyhow!(e))?;

        let mut content_type = String::new();
        let mut content_length: usize = 0;
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).await.map_err(|e| anyhow!(e))?;
            let trimmed = line.trim();
            if trimmed.is_empty() {
                break;
            }
            if let Some((k, v)) = trimmed.split_once(':') {
                let k = k.trim().to_lowercase();
                if k == "content-type" {
                    content_type = v.trim().to_string();
                }
                if k == "content-length" {
                    content_length = v.trim().parse().unwrap_or(0);
                }
            }
        }
        let mut body = vec![0u8; content_length];
        if content_length > 0 {
            reader.read_exact(&mut body).await.map_err(|e| anyhow!(e))?;
        }

        if !content_type.contains("application/json") {
            let error_resp = r#"{"type":"error","error":{"type":"invalid_request_error","message":"Invalid request format"}}"#;
            let response = format!(
                "HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                error_resp.len(),
                error_resp
            );
            writer
                .write_all(response.as_bytes())
                .await
                .map_err(|e| anyhow!(e))?;
            return Ok::<bool, anyhow::Error>(false);
        }

        let success = serde_json::json!({
            "access_token": "at",
            "refresh_token": "rt",
            "expires_in": 3600
        })
        .to_string();
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
            success.len(),
            success
        );
        writer
            .write_all(response.as_bytes())
            .await
            .map_err(|e| anyhow!(e))?;
        Ok(true)
    });

    let url = format!("http://127.0.0.1:{}/v1/oauth/token", port);
    let result = exchange_code_at_url(&url, "code", "verifier", "https://redir", None).await;

    let server_accepted = handle.await.map_err(|e| anyhow!(e))??;
    assert!(
        server_accepted,
        "Server should have accepted the Claude Code-style JSON request"
    );
    assert!(result.is_ok(), "Exchange should succeed with JSON");
    Ok(())
}

// ========================
// Token response parsing
// ========================

#[tokio::test]
async fn exchange_parses_optional_id_token() -> Result<()> {
    let body_with = serde_json::json!({
        "access_token": "at",
        "refresh_token": "rt",
        "expires_in": 3600,
        "id_token": "idt_value"
    })
    .to_string();
    let (port, _handle) = mock_token_server(200, &body_with).await;
    let url = format!("http://127.0.0.1:{}/token", port);
    let result = exchange_code_at_url(&url, "c", "v", "r", None).await?;
    assert_eq!(result.id_token, Some("idt_value".to_string()));
    Ok(())
}

#[tokio::test]
async fn exchange_handles_missing_id_token() -> Result<()> {
    let body_without = serde_json::json!({
        "access_token": "at",
        "refresh_token": "rt",
        "expires_in": 3600
    })
    .to_string();
    let (port, _handle) = mock_token_server(200, &body_without).await;
    let url = format!("http://127.0.0.1:{}/token", port);
    let result = exchange_code_at_url(&url, "c", "v", "r", None).await?;
    assert!(result.id_token.is_none());
    Ok(())
}

#[tokio::test]
async fn exchange_sets_expires_at_in_future() -> Result<()> {
    let body = serde_json::json!({
        "access_token": "at",
        "refresh_token": "rt",
        "expires_in": 3600
    })
    .to_string();
    let (port, _handle) = mock_token_server(200, &body).await;
    let url = format!("http://127.0.0.1:{}/token", port);
    let before = chrono::Utc::now().timestamp_millis();
    let result = exchange_code_at_url(&url, "c", "v", "r", None).await?;
    let after = chrono::Utc::now().timestamp_millis();
    assert!(result.expires_at >= before + 3600 * 1000);
    assert!(result.expires_at <= after + 3600 * 1000);
    Ok(())
}

// ========================
// Special characters / URL encoding
// ========================

#[test]
fn claude_exchange_handles_special_chars_in_code() -> Result<()> {
    let (_url, _ct, body) = build_claude_exchange_request(
        "code+with/special=chars&more",
        "verifier",
        claude::REDIRECT_URI,
        None,
    );
    let body = json_body(body)?;
    assert_eq!(
        require_json_str(&body, "code")?,
        "code+with/special=chars&more"
    );
    Ok(())
}

#[test]
fn openai_redirect_uri_format() {
    let uri = openai::redirect_uri(1455);
    assert_eq!(uri, "http://localhost:1455/auth/callback");
    let uri2 = openai::redirect_uri(9999);
    assert_eq!(uri2, "http://localhost:9999/auth/callback");
}

// ========================
// Provider token request content types match their upstream CLIs.
// ========================

#[test]
fn token_requests_use_expected_content_types() {
    let checks: Vec<(&str, String, &str)> = vec![
        (
            "claude_exchange",
            build_claude_exchange_request("c", "v", "r", None).1,
            "application/json",
        ),
        (
            "claude_exchange_with_state",
            build_claude_exchange_request("c", "v", "r", Some("s")).1,
            "application/json",
        ),
        (
            "claude_refresh",
            build_claude_refresh_request("rt").1,
            "application/json",
        ),
        (
            "openai_exchange",
            build_openai_exchange_request("c", "v", "r").1,
            "application/x-www-form-urlencoded",
        ),
        (
            "openai_refresh",
            build_openai_refresh_request("rt").1,
            "application/x-www-form-urlencoded",
        ),
    ];
    for (name, ct, expected) in checks {
        assert_eq!(ct, expected, "{name} must use {expected}, got {ct}");
    }
}

/// The token can be refreshed, or another login can take the label, while a
/// profile is on its way. Only the login it was asked for gets its email and plan.
#[tokio::test]
async fn a_late_claude_profile_is_saved_only_for_the_login_it_was_asked_for() -> Result<()> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let _lock = crate::storage::lock_test_env();
    for refreshed in [true, false] {
        let temp = tempfile::TempDir::new()?;
        let _home = EnvVarGuard::set("JCODE_HOME", temp.path());
        let login = |name: &str| claude_auth::AnthropicAccount {
            record_id: None,
            label: "claude-otter".into(),
            access: format!("{name}-access"),
            refresh: format!("{name}-refresh"),
            expires: 1,
            email: None,
            subscription_type: None,
            scopes: Vec::new(),
        };
        let label = claude_auth::upsert_account(login("first"))?;
        let asked = claude_auth::list_accounts()?.remove(0);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let url = format!("http://{}/profile", listener.local_addr()?);
        set_token_url_override_for_tests(TokenUrlProvider::ClaudeProfile, Some(url));
        let server = async {
            let (mut socket, _) = listener.accept().await?;
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                request.push(socket.read_u8().await?);
            }
            if refreshed {
                claude_auth::update_account_tokens(&label, "second-access", "second-refresh", 2)?;
            } else {
                claude_auth::upsert_account(login("second"))?;
            }
            let body = r#"{"account":{"email":"first@example.invalid"},"organization":{"subscription_type":"pro"}}"#;
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            socket.write_all((head + body).as_bytes()).await?;
            Ok::<_, anyhow::Error>(())
        };
        let (answered, updated) = tokio::join!(server, update_claude_account_profile(&asked));
        set_token_url_override_for_tests(TokenUrlProvider::ClaudeProfile, None);
        answered?;
        updated?;
        let accounts = claude_auth::list_accounts()?;
        assert_eq!(accounts.len(), 1);
        assert_eq!(accounts[0].access, "second-access");
        let saved = (
            accounts[0].email.as_deref(),
            accounts[0].subscription_type.as_deref(),
        );
        let expected = refreshed
            .then_some(("first@example.invalid", "pro"))
            .unzip();
        assert_eq!(saved, expected, "refreshed: {refreshed}");
    }
    Ok(())
}

// Purpose: Inspect Claude token exchange requests and verify callback state, scope errors and documented OpenAI redirects.
// Invariants: Use local responses, enforce state precedence and surface unusable grants and provider challenges.
// Outbound module/file tree:
// crates/jcode-base/src/auth/oauth_tests/flow/exchange.rs
// ├── OAUTH.md
// ├── crates/jcode-base/src/auth/oauth.rs
// ├── crates/jcode-base/src/auth/oauth/claude_login.rs
// ├── crates/jcode-base/src/auth/oauth/openai_login_helpers.rs
// ├── crates/jcode-base/src/auth/oauth_tests/flow.rs
// ├── crates/jcode-base/src/auth/oauth_tests/mod.rs
// ├── crates/jcode-base/src/auth/oauth_tests/request_helpers.rs
// ├── external: anyhow [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

// ========================
// Mock server integration: Claude exchange
// ========================

#[tokio::test]
async fn claude_exchange_mock_server_receives_json() -> Result<()> {
    let success_body = serde_json::json!({
        "access_token": "at_mock",
        "refresh_token": "rt_mock",
        "expires_in": 3600,
        "id_token": "idt_mock"
    })
    .to_string();
    let (port, handle) = mock_token_server(200, &success_body).await;

    let url = format!("http://127.0.0.1:{}/v1/oauth/token", port);
    let result =
        exchange_code_at_url(&url, "code123", "verifier456", "https://redir", None).await?;

    assert_eq!(result.access_token, "at_mock");
    assert_eq!(result.refresh_token, "rt_mock");
    assert_eq!(result.id_token, Some("idt_mock".to_string()));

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
    assert_eq!(require_json_str(&body, "grant_type")?, "authorization_code");
    assert_eq!(require_json_str(&body, "code")?, "code123");
    assert_eq!(require_json_str(&body, "code_verifier")?, "verifier456");
    assert_eq!(require_json_str(&body, "state")?, "verifier456");
    Ok(())
}

#[tokio::test]
async fn claude_exchange_mock_server_with_state() -> Result<()> {
    let success_body = serde_json::json!({
        "access_token": "at",
        "refresh_token": "rt",
        "expires_in": 3600
    })
    .to_string();
    let (port, handle) = mock_token_server(200, &success_body).await;

    let url = format!("http://127.0.0.1:{}/v1/oauth/token", port);
    let _ = exchange_code_at_url(&url, "c", "v", "https://r", Some("my_state")).await?;

    let (_method, _path, _headers, body) = handle.await.map_err(|e| anyhow!(e))?;
    let body: serde_json::Value = serde_json::from_str(&body)?;
    assert_eq!(require_json_str(&body, "state")?, "my_state");
    Ok(())
}

#[tokio::test]
async fn claude_exchange_uses_state_from_url_query_when_present() -> Result<()> {
    let success_body = serde_json::json!({
        "access_token": "at",
        "refresh_token": "rt",
        "expires_in": 3600
    })
    .to_string();
    let (port, handle) = mock_token_server(200, &success_body).await;

    let url = format!("http://127.0.0.1:{}/v1/oauth/token", port);
    let _ = exchange_claude_code_at_url(
        &url,
        "query_state",
        "https://example.com/callback?code=test_code&state=query_state",
        "https://r",
    )
    .await?;

    let (_method, _path, _headers, body) = handle.await.map_err(|e| anyhow!(e))?;
    let body: serde_json::Value = serde_json::from_str(&body)?;
    assert_eq!(require_json_str(&body, "state")?, "query_state");
    assert_eq!(require_json_str(&body, "code")?, "test_code");
    Ok(())
}

#[tokio::test]
async fn claude_exchange_uses_claude_code_token_headers() -> Result<()> {
    let success_body = serde_json::json!({
        "access_token": "at",
        "refresh_token": "rt",
        "expires_in": 3600
    })
    .to_string();
    let (port, handle) = mock_token_server(200, &success_body).await;

    let url = format!("http://127.0.0.1:{}/v1/oauth/token", port);
    let _ = exchange_claude_code_at_url(&url, "verifier", "plain_code", "https://r").await?;

    let (_method, _path, headers, _body) = handle.await.map_err(|e| anyhow!(e))?;
    assert_eq!(
        headers.get("content-type").map(String::as_str),
        Some("application/json")
    );
    assert!(
        !headers.contains_key("origin"),
        "unexpected Origin: {headers:?}"
    );
    assert!(
        !headers.contains_key("referer"),
        "unexpected Referer: {headers:?}"
    );
    assert!(
        !headers.contains_key("sec-fetch-mode"),
        "unexpected Sec-Fetch-Mode: {headers:?}"
    );
    Ok(())
}

#[tokio::test]
async fn claude_exchange_rejects_token_without_inference_scope() -> Result<()> {
    let success_body = serde_json::json!({
        "access_token": "at",
        "refresh_token": "rt",
        "expires_in": 3600,
        "scope": "org:create_api_key user:profile"
    })
    .to_string();
    let (port, _handle) = mock_token_server(200, &success_body).await;

    let url = format!("http://127.0.0.1:{}/v1/oauth/token", port);
    let err = exchange_claude_code_at_url(&url, "verifier", "plain_code", "https://r")
        .await
        .expect_err("token without user:inference should be rejected")
        .to_string();

    assert!(err.contains("user:inference"), "unexpected error: {err}");
    assert!(err.contains("Claude.ai OAuth"), "unexpected error: {err}");
    Ok(())
}

#[tokio::test]
async fn claude_exchange_preserves_returned_scopes() -> Result<()> {
    let success_body = serde_json::json!({
        "access_token": "at",
        "refresh_token": "rt",
        "expires_in": 3600,
        "scope": "user:profile user:inference user:sessions:claude_code"
    })
    .to_string();
    let (port, _handle) = mock_token_server(200, &success_body).await;

    let url = format!("http://127.0.0.1:{}/v1/oauth/token", port);
    let tokens = exchange_claude_code_at_url(&url, "verifier", "plain_code", "https://r").await?;

    assert!(tokens.scopes.iter().any(|scope| scope == "user:inference"));
    Ok(())
}

#[tokio::test]
async fn claude_exchange_cloudflare_403_is_actionable() -> Result<()> {
    let challenge = "<!DOCTYPE html><title>Just a moment...</title><script src='/cdn-cgi/challenge-platform'></script>";
    let (port, _handle) = mock_token_server(403, challenge).await;

    let url = format!("http://127.0.0.1:{}/v1/oauth/token", port);
    let err = exchange_claude_code_at_url(&url, "verifier", "plain_code", "https://r")
        .await
        .expect_err("Cloudflare challenge should fail with guidance")
        .to_string();

    assert!(err.contains("Cloudflare"), "unexpected error: {err}");
    assert!(err.contains("VPN"), "unexpected error: {err}");
    assert!(err.contains("--no-browser"), "unexpected error: {err}");
    Ok(())
}

#[tokio::test]
async fn claude_exchange_rejects_state_mismatch() -> Result<()> {
    let result = exchange_claude_code_at_url(
        "http://127.0.0.1:1/v1/oauth/token",
        "expected_state",
        "https://example.com/callback?code=test_code&state=wrong_state",
        "https://r",
    )
    .await;

    let err = result.expect_err("state mismatch should fail before token exchange");
    assert!(
        err.to_string().contains("OAuth state mismatch"),
        "unexpected error: {err}"
    );
    Ok(())
}

#[test]
fn openai_docs_reference_current_callback_uri() -> Result<()> {
    // `CARGO_MANIFEST_DIR` is the crate directory (`crates/jcode-base`), but
    // OAUTH.md lives at the workspace root. The README is intentionally a
    // provider overview, so callback details belong in the canonical guide.
    // Walk up to the workspace root after the crate split.
    let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let repo_root = manifest_dir
        .ancestors()
        .find(|dir| dir.join("OAUTH.md").exists())
        .unwrap_or(manifest_dir);
    let expected = openai::default_redirect_uri();
    let content = std::fs::read_to_string(repo_root.join("OAUTH.md"))?;
    assert!(
        content.contains(&expected),
        "OAUTH.md should mention current OpenAI callback URI {expected}"
    );
    Ok(())
}

#[tokio::test]
async fn openai_callback_input_rejects_state_mismatch() -> Result<()> {
    let err = exchange_openai_callback_input(
        "verifier",
        "http://localhost:1455/auth/callback?code=abc123&state=wrong_state",
        "expected_state",
        "http://localhost:1455/auth/callback",
    )
    .await
    .expect_err("state mismatch should fail before token exchange");

    assert!(
        err.to_string().contains("OAuth state mismatch"),
        "unexpected error: {err}"
    );
    Ok(())
}

#[tokio::test]
async fn claude_exchange_falls_back_to_verifier_when_input_has_no_state() -> Result<()> {
    let success_body = serde_json::json!({
        "access_token": "at",
        "refresh_token": "rt",
        "expires_in": 3600
    })
    .to_string();
    let (port, handle) = mock_token_server(200, &success_body).await;

    let url = format!("http://127.0.0.1:{}/v1/oauth/token", port);
    let _ = exchange_claude_code_at_url(&url, "verifier_only", "plain_code", "https://r").await?;

    let (_method, _path, _headers, body) = handle.await.map_err(|e| anyhow!(e))?;
    let body: serde_json::Value = serde_json::from_str(&body)?;
    assert_eq!(require_json_str(&body, "state")?, "verifier_only");
    assert_eq!(require_json_str(&body, "code")?, "plain_code");
    Ok(())
}

#[tokio::test]
async fn claude_exchange_uses_verifier_when_input_state_is_empty() -> Result<()> {
    let success_body = serde_json::json!({
        "access_token": "at",
        "refresh_token": "rt",
        "expires_in": 3600
    })
    .to_string();
    let (port, handle) = mock_token_server(200, &success_body).await;

    let url = format!("http://127.0.0.1:{}/v1/oauth/token", port);
    let _ = exchange_claude_code_at_url(&url, "verifier_only", "plain_code#", "https://r").await?;

    let (_method, _path, _headers, body) = handle.await.map_err(|e| anyhow!(e))?;
    let body: serde_json::Value = serde_json::from_str(&body)?;
    assert_eq!(require_json_str(&body, "state")?, "verifier_only");
    Ok(())
}

#[tokio::test]
async fn claude_exchange_mock_server_error_propagates() -> Result<()> {
    let error_body =
        r#"{"type":"error","error":{"type":"invalid_request_error","message":"Invalid"}}"#;
    let (port, _handle) = mock_token_server(400, error_body).await;

    let url = format!("http://127.0.0.1:{}/v1/oauth/token", port);
    let result = exchange_code_at_url(&url, "c", "v", "https://r", None).await;
    assert!(result.is_err());
    let err_msg = result.unwrap_err().to_string();
    assert!(err_msg.contains("Token exchange failed"));
    Ok(())
}

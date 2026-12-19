// Purpose: Check authorization URLs, exchange and refresh encoding and plain or pasted callback parsing.
// Invariants: Require provider-specific content types, required parameters, redirect choices and state for complete callback input.
// Outbound module/file tree:
// crates/jcode-base/src/auth/oauth_tests/flow.rs
// ├── crates/jcode-base/src/auth/oauth.rs
// ├── crates/jcode-base/src/auth/oauth/claude_login.rs
// ├── crates/jcode-base/src/auth/oauth/claude_tokens.rs
// ├── crates/jcode-base/src/auth/oauth/openai_login_helpers.rs
// ├── crates/jcode-base/src/auth/oauth_tests/flow/exchange.rs
// ├── crates/jcode-base/src/auth/oauth_tests/flow/refresh.rs
// ├── crates/jcode-base/src/auth/oauth_tests/request_helpers.rs
// ├── external: anyhow [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: url [test]
// └── external: urlencoding [test]
use super::*;
use anyhow::{Result, anyhow};
use std::collections::HashMap;

fn utf8_body(body: Vec<u8>) -> Result<String> {
    String::from_utf8(body).map_err(|e| anyhow!(e))
}

fn json_body(body: Vec<u8>) -> Result<serde_json::Value> {
    serde_json::from_slice(&body).map_err(|e| anyhow!(e))
}

fn require_json_str<'a>(value: &'a serde_json::Value, key: &str) -> Result<&'a str> {
    value
        .get(key)
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| anyhow!("missing JSON string field: {key}"))
}

fn require_param<'a>(pairs: &'a HashMap<String, String>, key: &str) -> Result<&'a str> {
    pairs
        .get(key)
        .map(String::as_str)
        .ok_or_else(|| anyhow!("missing form/query param: {key}"))
}

#[test]
fn claude_exchange_request_uses_json_like_claude_code() -> Result<()> {
    let (_url, content_type, _body) =
        build_claude_exchange_request("code123", "verifier456", claude::REDIRECT_URI, None);
    assert_eq!(content_type, "application/json");
    assert_ne!(content_type, "application/x-www-form-urlencoded");
    Ok(())
}

#[test]
fn claude_exchange_request_body_is_json() -> Result<()> {
    let (_url, _ct, body) =
        build_claude_exchange_request("code123", "verifier456", claude::REDIRECT_URI, None);
    let body = json_body(body)?;
    assert_eq!(require_json_str(&body, "grant_type")?, "authorization_code");
    Ok(())
}

#[test]
fn claude_refresh_request_uses_json_like_claude_code() -> Result<()> {
    let (_url, content_type, _body) = build_claude_refresh_request("rt_test");
    assert_eq!(content_type, "application/json");
    assert_ne!(content_type, "application/x-www-form-urlencoded");
    Ok(())
}

#[test]
fn claude_refresh_request_body_is_json() -> Result<()> {
    let (_url, _ct, body) = build_claude_refresh_request("rt_test");
    let body = json_body(body)?;
    assert_eq!(require_json_str(&body, "grant_type")?, "refresh_token");
    Ok(())
}

// ========================
// Claude exchange request body validation
// ========================

#[test]
fn claude_exchange_request_contains_required_fields() -> Result<()> {
    let (_url, _ct, body) = build_claude_exchange_request(
        "auth_code_xyz",
        "verifier_abc",
        "https://example.com/callback",
        None,
    );
    let body = json_body(body)?;
    assert_eq!(require_json_str(&body, "grant_type")?, "authorization_code");
    assert_eq!(require_json_str(&body, "client_id")?, claude::CLIENT_ID);
    assert_eq!(require_json_str(&body, "code")?, "auth_code_xyz");
    assert_eq!(require_json_str(&body, "code_verifier")?, "verifier_abc");
    assert_eq!(
        require_json_str(&body, "redirect_uri")?,
        "https://example.com/callback"
    );
    assert_eq!(require_json_str(&body, "state")?, "verifier_abc");
    Ok(())
}

#[test]
fn claude_exchange_request_includes_state_when_present() -> Result<()> {
    let (_url, _ct, body) = build_claude_exchange_request(
        "code",
        "verifier",
        claude::REDIRECT_URI,
        Some("state_value"),
    );
    let body = json_body(body)?;
    assert_eq!(require_json_str(&body, "state")?, "state_value");
    Ok(())
}

#[test]
fn claude_exchange_request_targets_correct_url() -> Result<()> {
    let (url, _ct, _body) = build_claude_exchange_request("c", "v", claude::REDIRECT_URI, None);
    assert_eq!(url, "https://platform.claude.com/v1/oauth/token");
    Ok(())
}

// ========================
// Claude refresh request body validation
// ========================

#[test]
fn claude_refresh_request_contains_required_fields() -> Result<()> {
    let (_url, _ct, body) = build_claude_refresh_request("rt_refresh_token_value");
    let body = json_body(body)?;
    assert_eq!(require_json_str(&body, "grant_type")?, "refresh_token");
    assert_eq!(
        require_json_str(&body, "refresh_token")?,
        "rt_refresh_token_value"
    );
    assert_eq!(require_json_str(&body, "client_id")?, claude::CLIENT_ID);
    assert_eq!(require_json_str(&body, "scope")?, claude::REFRESH_SCOPES);
    Ok(())
}

#[test]
fn claude_refresh_request_can_omit_scope_for_legacy_fallback() -> Result<()> {
    let (_url, _ct, body) = build_claude_refresh_request_with_scope("rt_refresh_token_value", None);
    let body = json_body(body)?;
    assert_eq!(require_json_str(&body, "grant_type")?, "refresh_token");
    assert_eq!(
        require_json_str(&body, "refresh_token")?,
        "rt_refresh_token_value"
    );
    assert_eq!(require_json_str(&body, "client_id")?, claude::CLIENT_ID);
    assert!(body.get("scope").is_none());
    Ok(())
}

#[test]
fn claude_refresh_invalid_scope_detection_matches_anthropic_error() {
    let err = anyhow::anyhow!(
        "Token refresh failed: {{\"error\": \"invalid_scope\", \"error_description\": \"The requested scope is invalid, unknown, or malformed.\"}}"
    );
    assert!(claude_refresh_error_is_invalid_scope(&err));
}

#[test]
fn claude_scope_validation_requires_inference_when_scope_is_reported() {
    let ok = vec!["user:profile".to_string(), "user:inference".to_string()];
    assert!(ensure_claude_inference_scope(&ok, "token refresh").is_ok());

    let missing = vec!["org:create_api_key".to_string(), "user:profile".to_string()];
    let err = ensure_claude_inference_scope(&missing, "token refresh")
        .expect_err("reported scopes without inference should fail")
        .to_string();
    assert!(err.contains("user:inference"), "unexpected error: {err}");

    // Some mock/legacy token endpoints omit `scope`; absence should not be
    // treated as proof that the token is bad.
    assert!(ensure_claude_inference_scope(&[], "token refresh").is_ok());
}

#[test]
fn claude_refresh_request_targets_correct_url() -> Result<()> {
    let (url, _ct, _body) = build_claude_refresh_request("rt");
    assert_eq!(url, "https://platform.claude.com/v1/oauth/token");
    Ok(())
}

// ========================
// OpenAI exchange request validation
// ========================

#[test]
fn openai_exchange_request_uses_form_urlencoded() -> Result<()> {
    let (_url, content_type, _body) =
        build_openai_exchange_request("code", "verifier", "http://localhost:1455/auth/callback");
    assert_eq!(content_type, "application/x-www-form-urlencoded");
    Ok(())
}

#[test]
fn openai_exchange_request_contains_required_fields() -> Result<()> {
    let (_url, _ct, body) = build_openai_exchange_request(
        "oai_code_123",
        "oai_verifier",
        "http://localhost:1455/auth/callback",
    );
    let body_str = utf8_body(body)?;
    assert!(body_str.contains("grant_type=authorization_code"));
    assert!(body_str.contains(&format!("client_id={}", openai::CLIENT_ID)));
    assert!(body_str.contains("code=oai_code_123"));
    assert!(body_str.contains("code_verifier=oai_verifier"));
    assert!(body_str.contains("redirect_uri="));
    Ok(())
}

#[test]
fn openai_exchange_request_targets_correct_url() -> Result<()> {
    let (url, _ct, _body) = build_openai_exchange_request("c", "v", "http://localhost/cb");
    assert_eq!(url, "https://auth.openai.com/oauth/token");
    Ok(())
}

// ========================
// OpenAI refresh request validation
// ========================

#[test]
fn openai_refresh_request_uses_form_urlencoded() -> Result<()> {
    let (_url, content_type, _body) = build_openai_refresh_request("rt_oai");
    assert_eq!(content_type, "application/x-www-form-urlencoded");
    Ok(())
}

#[test]
fn openai_refresh_request_contains_required_fields() -> Result<()> {
    let (_url, _ct, body) = build_openai_refresh_request("rt_oai_value");
    let body_str = utf8_body(body)?;
    assert!(body_str.contains("grant_type=refresh_token"));
    assert!(body_str.contains(&format!("client_id={}", openai::CLIENT_ID)));
    assert!(body_str.contains("refresh_token=rt_oai_value"));
    Ok(())
}

#[test]
fn openai_refresh_request_targets_correct_url() -> Result<()> {
    let (url, _ct, _body) = build_openai_refresh_request("rt");
    assert_eq!(url, "https://auth.openai.com/oauth/token");
    Ok(())
}

// ========================
// Auth URL construction
// ========================

#[test]
fn claude_auth_url_contains_required_params() -> Result<()> {
    let (verifier, challenge) = generate_pkce();
    let auth_url = format!(
        "{}?code=true&client_id={}&response_type=code&redirect_uri={}&scope={}&code_challenge={}&code_challenge_method=S256&state={}",
        claude::AUTHORIZE_URL,
        claude::CLIENT_ID,
        urlencoding::encode(claude::REDIRECT_URI),
        urlencoding::encode(claude::SCOPES),
        challenge,
        verifier,
    );
    let parsed = url::Url::parse(&auth_url).map_err(|e| anyhow!(e))?;
    let params: HashMap<String, String> = parsed
        .query_pairs()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    assert_eq!(require_param(&params, "code")?, "true");
    assert_eq!(require_param(&params, "client_id")?, claude::CLIENT_ID);
    assert_eq!(require_param(&params, "response_type")?, "code");
    assert_eq!(
        require_param(&params, "redirect_uri")?,
        claude::REDIRECT_URI
    );
    assert_eq!(require_param(&params, "scope")?, claude::SCOPES);
    assert_eq!(require_param(&params, "code_challenge")?, challenge);
    assert_eq!(require_param(&params, "code_challenge_method")?, "S256");
    assert_eq!(require_param(&params, "state")?, verifier);
    assert_eq!(parsed.host_str(), Some("claude.com"));
    assert_eq!(parsed.path(), "/cai/oauth/authorize");
    Ok(())
}

#[test]
fn openai_auth_url_contains_required_params() -> Result<()> {
    let (_verifier, challenge) = generate_pkce();
    let state = generate_state();
    let redirect_uri = openai::redirect_uri(openai::DEFAULT_PORT);
    let auth_url = format!(
        "{}?response_type=code&client_id={}&redirect_uri={}&scope={}&code_challenge={}&code_challenge_method=S256&state={}",
        openai::AUTHORIZE_URL,
        openai::CLIENT_ID,
        urlencoding::encode(&redirect_uri),
        urlencoding::encode(openai::SCOPES),
        challenge,
        state,
    );
    let parsed = url::Url::parse(&auth_url).map_err(|e| anyhow!(e))?;
    let params: HashMap<String, String> = parsed
        .query_pairs()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    assert_eq!(require_param(&params, "response_type")?, "code");
    assert_eq!(require_param(&params, "client_id")?, openai::CLIENT_ID);
    assert_eq!(require_param(&params, "redirect_uri")?, redirect_uri);
    assert_eq!(require_param(&params, "scope")?, openai::SCOPES);
    assert_eq!(require_param(&params, "code_challenge")?, challenge);
    assert_eq!(require_param(&params, "code_challenge_method")?, "S256");
    assert_eq!(require_param(&params, "state")?, state);
    Ok(())
}

#[test]
fn claude_auth_url_with_dynamic_redirect_uri() -> Result<()> {
    let (verifier, challenge) = generate_pkce();
    let dynamic_redirect = "http://localhost:34531/callback";
    let auth_url = format!(
        "{}?code=true&client_id={}&response_type=code&redirect_uri={}&scope={}&code_challenge={}&code_challenge_method=S256&state={}",
        claude::AUTHORIZE_URL,
        claude::CLIENT_ID,
        urlencoding::encode(dynamic_redirect),
        urlencoding::encode(claude::SCOPES),
        challenge,
        verifier,
    );
    let parsed = url::Url::parse(&auth_url).map_err(|e| anyhow!(e))?;
    let params: HashMap<String, String> = parsed
        .query_pairs()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    assert_eq!(require_param(&params, "redirect_uri")?, dynamic_redirect);
    Ok(())
}

// ========================
// Code parsing (plain code, URL, code#state)
// ========================

#[test]
fn parse_plain_auth_code() -> Result<()> {
    let input = "abc123def456";
    let (raw_code, state) = parse_claude_code_input(input)?;
    assert_eq!(raw_code, "abc123def456");
    assert!(state.is_none());
    Ok(())
}

#[test]
fn parse_code_from_url() -> Result<()> {
    let input = "https://example.com/callback?code=mycode123&state=mystate";
    let (raw_code, state) = parse_claude_code_input(input)?;
    assert_eq!(raw_code, "mycode123");
    assert_eq!(state, Some("mystate".to_string()));
    Ok(())
}

#[test]
fn parse_code_from_query_string() -> Result<()> {
    let input = "code=mycode456&state=s";
    let (raw_code, state) = parse_claude_code_input(input)?;
    assert_eq!(raw_code, "mycode456");
    assert_eq!(state, Some("s".to_string()));
    Ok(())
}

#[test]
fn parse_code_hash_state_format() -> Result<()> {
    let raw_code = "authcode789#statevalue";
    let (code, state) = parse_claude_code_input(raw_code)?;
    assert_eq!(code, "authcode789");
    assert_eq!(state, Some("statevalue".to_string()));
    Ok(())
}

#[test]
fn parse_code_without_hash() -> Result<()> {
    let raw_code = "authcode_no_hash";
    let (code, state) = parse_claude_code_input(raw_code)?;
    assert_eq!(code, "authcode_no_hash");
    assert!(state.is_none());
    Ok(())
}

#[test]
fn parse_code_trims_input_whitespace() -> Result<()> {
    let input = "   authcode_trim   ";
    let (code, state) = parse_claude_code_input(input)?;
    assert_eq!(code, "authcode_trim");
    assert!(state.is_none());
    Ok(())
}

#[test]
fn parse_code_url_with_whitespace_extracts_state() -> Result<()> {
    let input = "   https://example.com/callback?code=mycode&state=mystate   ";
    let (code, state) = parse_claude_code_input(input)?;
    assert_eq!(code, "mycode");
    assert_eq!(state, Some("mystate".to_string()));
    Ok(())
}

#[test]
fn parse_code_rejects_empty_input() {
    let err = parse_claude_code_input("   ").expect_err("empty input should fail");
    assert!(err.to_string().contains("No authorization code provided"));
}

#[test]
fn parse_code_rejects_empty_code_query_param() {
    let err = parse_claude_code_input("code=&state=abc")
        .expect_err("empty code query parameter should fail");
    assert!(err.to_string().contains("No authorization code provided"));
}

#[test]
fn parse_callback_input_requires_state() {
    let err = parse_callback_input_with_state("just-a-code")
        .expect_err("plain code should not satisfy stateful callback parsing");
    assert!(err.to_string().contains("full callback URL"));
}

#[test]
fn parse_callback_input_extracts_code_and_state() -> Result<()> {
    let (code, state) = parse_callback_input_with_state(
        "http://localhost:1455/auth/callback?code=mycode&state=mystate",
    )?;
    assert_eq!(code, "mycode");
    assert_eq!(state, "mystate");
    Ok(())
}

#[test]
fn claude_redirect_uri_uses_manual_callback_for_platform_url() -> Result<()> {
    let selected = claude_redirect_uri_for_input(
        "https://platform.claude.com/oauth/code/callback?code=abc&state=xyz",
        "http://localhost:9999/callback",
    );
    assert_eq!(selected, claude::REDIRECT_URI);
    Ok(())
}

#[test]
fn claude_redirect_uri_accepts_legacy_console_callback_url() -> Result<()> {
    let selected = claude_redirect_uri_for_input(
        "https://console.anthropic.com/oauth/code/callback?code=abc&state=xyz",
        "http://localhost:9999/callback",
    );
    assert_eq!(selected, claude::REDIRECT_URI);
    Ok(())
}

#[test]
fn claude_redirect_uri_keeps_localhost_fallback_for_raw_code() -> Result<()> {
    let selected = claude_redirect_uri_for_input("abc123", "http://localhost:9999/callback");
    assert_eq!(selected, "http://localhost:9999/callback");
    Ok(())
}

mod exchange;
mod refresh;

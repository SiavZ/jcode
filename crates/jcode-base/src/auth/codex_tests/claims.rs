// Purpose: Parse synthetic JWT and legacy auth payloads with and without explicit expiration.
// Invariants: Recover millisecond expiry only from usable claims and keep explicit timestamps authoritative.
// Outbound module/file tree:
// crates/jcode-base/src/auth/codex_tests/claims.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── external: base64 [test]
// └── external: serde_json [test]
use super::*;

#[test]
fn auth_file_with_oauth_tokens() {
    let json = r#"{
        "tokens": {
            "access_token": "at_openai_123",
            "refresh_token": "rt_openai_456",
            "id_token": "header.payload.signature",
            "account_id": "acct_789",
            "expires_at": 9999999999999
        }
    }"#;
    let file: LegacyAuthFile = serde_json::from_str(json).unwrap();
    let tokens = file.tokens.unwrap();
    assert_eq!(tokens.access_token, "at_openai_123");
    assert_eq!(tokens.refresh_token, "rt_openai_456");
    assert_eq!(
        tokens.id_token,
        Some("header.payload.signature".to_string())
    );
    assert_eq!(tokens.account_id, Some("acct_789".to_string()));
    assert_eq!(tokens.expires_at, Some(9999999999999));
}

#[test]
fn auth_file_with_api_key_only() {
    let json = r#"{
        "OPENAI_API_KEY": "sk-test-key-123"
    }"#;
    let file: LegacyAuthFile = serde_json::from_str(json).unwrap();
    assert!(file.tokens.is_none());
    assert_eq!(file.api_key, Some("sk-test-key-123".to_string()));
}

#[test]
fn auth_file_minimal_tokens() {
    let json = r#"{
        "tokens": {
            "access_token": "at",
            "refresh_token": "rt"
        }
    }"#;
    let file: LegacyAuthFile = serde_json::from_str(json).unwrap();
    let tokens = file.tokens.unwrap();
    assert_eq!(tokens.access_token, "at");
    assert!(tokens.id_token.is_none());
    assert!(tokens.account_id.is_none());
    assert!(tokens.expires_at.is_none());
}

#[test]
fn decode_jwt_payload_valid() {
    let payload = serde_json::json!({
        "sub": "user123",
        "https://api.openai.com/auth": {
            "chatgpt_account_id": "acct_abc"
        }
    });
    let payload_b64 = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&payload).unwrap());
    let token = format!("header.{}.signature", payload_b64);

    let decoded = decode_jwt_payload(&token).unwrap();
    assert_eq!(decoded["sub"], "user123");
}

fn jwt_with_exp(exp_secs: i64) -> String {
    let payload = serde_json::json!({ "exp": exp_secs });
    let payload_b64 = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&payload).unwrap());
    format!("header.{}.signature", payload_b64)
}

#[test]
fn expires_at_from_access_token_reads_exp_claim_as_millis() {
    // The Codex `auth.json` stores no `expires_at`; we recover it from the
    // access-token JWT `exp` (seconds) and report it in millis.
    let token = jwt_with_exp(1_780_000_000);
    assert_eq!(
        expires_at_from_access_token(&token),
        Some(1_780_000_000_000)
    );
}

#[test]
fn expires_at_from_access_token_handles_missing_exp_and_garbage() {
    let no_exp = {
        let payload = serde_json::json!({ "sub": "u" });
        let payload_b64 = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&payload).unwrap());
        format!("header.{}.signature", payload_b64)
    };
    assert_eq!(expires_at_from_access_token(&no_exp), None);
    assert_eq!(expires_at_from_access_token("not-a-jwt"), None);
    assert_eq!(expires_at_from_access_token(""), None);
}

#[test]
fn legacy_tokens_without_expiry_recover_expires_at_from_jwt() {
    // Reproduces the onboarding bug: the imported Codex token carries no
    // explicit `expires_at`, so we must derive it from the JWT so jcode can
    // refresh proactively instead of sending a dead token and forcing /login.
    let tokens = LegacyTokens {
        access_token: jwt_with_exp(1_780_000_000),
        refresh_token: "rt_example".to_string(),
        id_token: None,
        account_id: Some("acct".to_string()),
        expires_at: None,
    };
    let creds = credentials_from_legacy_tokens(&tokens);
    assert_eq!(creds.expires_at, Some(1_780_000_000_000));
}

#[test]
fn explicit_expires_at_takes_precedence_over_jwt() {
    let tokens = LegacyTokens {
        access_token: jwt_with_exp(1_780_000_000),
        refresh_token: "rt_example".to_string(),
        id_token: None,
        account_id: None,
        expires_at: Some(9_999_999_999_000),
    };
    let creds = credentials_from_legacy_tokens(&tokens);
    assert_eq!(creds.expires_at, Some(9_999_999_999_000));
}

#[test]
fn extract_account_id_from_jwt() {
    let payload = serde_json::json!({
        "https://api.openai.com/auth": {
            "chatgpt_account_id": "acct_test_123"
        }
    });
    let payload_b64 = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&payload).unwrap());
    let token = format!("header.{}.signature", payload_b64);

    assert_eq!(
        extract_account_id(&token),
        Some("acct_test_123".to_string())
    );
}

#[test]
fn extract_email_from_jwt() {
    let payload = serde_json::json!({
        "email": "user@example.com"
    });
    let payload_b64 = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&payload).unwrap());
    let token = format!("header.{}.signature", payload_b64);

    assert_eq!(extract_email(&token), Some("user@example.com".to_string()));
}

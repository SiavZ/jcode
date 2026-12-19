// Purpose: Check scope selection, expiry skew, proxy identity, home resolution and loopback token rotation.
// Invariants: Preserve other CLI settings and reject mismatched issuers and unsupported auth modes.
// Outbound module/file tree:
// crates/jcode-base/src/auth/grok_build/tests.rs
// ├── crates/jcode-base/src/auth/grok_build.rs
// ├── external: base64 [test]
// ├── external: chrono [test]
// ├── external: reqwest [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

fn scoped(entry: &str) -> String {
    format!(r#"{{"{}": {entry}}}"#, credential_scope_key())
}

fn fake_jwt(claims: &str) -> String {
    let engine = base64::engine::general_purpose::URL_SAFE_NO_PAD;
    format!(
        "{}.{}.sig",
        engine.encode(r#"{"alg":"none"}"#),
        engine.encode(claims)
    )
}

#[test]
fn selects_only_the_grok_cli_oidc_scope() {
    let json = format!(
        r#"{{
            "https://other.example::abc": {{"key":"wrong","auth_mode":"oidc"}},
            "https://auth.x.ai::some-other-client": {{"key":"wrong2"}},
            "{}": {{"key":"right","auth_mode":"oidc","refresh_token":"r1",
                    "oidc_issuer":"https://auth.x.ai","oidc_client_id":"{OAUTH_CLIENT_ID}"}}
        }}"#,
        credential_scope_key()
    );
    let credential = parse_credential(json.as_bytes()).unwrap();
    assert_eq!(credential.access_token, "right");
    assert_eq!(credential.refresh_token.as_deref(), Some("r1"));
    assert_eq!(credential.expires_at, None);
}

#[test]
fn rejects_api_key_mode_mismatched_issuer_and_empty_keys() {
    assert!(parse_credential(b"{}").is_none());
    assert!(parse_credential(b"not json").is_none());
    assert!(parse_credential(br#"{"https://auth.x.ai::client":{"key":"token"}}"#).is_none());
    assert!(parse_credential(scoped(r#"{"key":""}"#).as_bytes()).is_none());
    assert!(parse_credential(scoped(r#"{"key":"k","auth_mode":"api_key"}"#).as_bytes()).is_none());
    assert!(
        parse_credential(scoped(r#"{"key":"k","oidc_issuer":"https://evil"}"#).as_bytes())
            .is_none()
    );
    assert!(parse_credential(scoped(r#"{"key":"k"}"#).as_bytes()).is_some());
}

#[test]
fn honours_expires_at_with_skew_and_jwt_exp_fallback() {
    let now = chrono::DateTime::parse_from_rfc3339("2026-09-23T12:00:00Z")
        .unwrap()
        .with_timezone(&chrono::Utc);
    let fresh =
        parse_credential(scoped(r#"{"key":"k","expires_at":"2026-09-23T13:00:00Z"}"#).as_bytes())
            .unwrap();
    assert!(!fresh.needs_refresh_at(now));
    let nearly = parse_credential(
        scoped(r#"{"key":"k","expires_at":"2026-09-23T12:00:30+00:00"}"#).as_bytes(),
    )
    .unwrap();
    assert!(nearly.needs_refresh_at(now), "inside the refresh skew");
    let garbage =
        parse_credential(scoped(r#"{"key":"k","expires_at":"soon"}"#).as_bytes()).unwrap();
    assert!(
        garbage.needs_refresh_at(now),
        "unparseable expiry refreshes"
    );

    let jwt = fake_jwt(&format!(r#"{{"exp":{}}}"#, now.timestamp() - 5));
    let from_jwt = parse_credential(scoped(&format!(r#"{{"key":"{jwt}"}}"#)).as_bytes()).unwrap();
    assert!(from_jwt.needs_refresh_at(now));
}

#[test]
fn store_tokens_preserves_other_scopes_and_cli_fields() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("auth.json");
    std::fs::write(
        &path,
        format!(
            r#"{{"https://other::x": {{"key":"keep"}},
                "{}": {{"key":"old","refresh_token":"r-old","team_id":"t1"}}}}"#,
            credential_scope_key()
        ),
    )
    .unwrap();
    let now = chrono::Utc::now();
    store_tokens_at(
        &path,
        TokenResponse {
            access_token: fake_jwt(r#"{"sub":"u1","email":"a@b.c"}"#),
            refresh_token: None,
            expires_in: Some(3600),
        },
        Some("r-old"),
        now,
    )
    .unwrap();
    let raw: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(raw["https://other::x"]["key"], "keep");
    let entry = &raw[credential_scope_key().as_str()];
    assert_eq!(entry["team_id"], "t1");
    assert_eq!(entry["refresh_token"], "r-old");
    assert_eq!(entry["user_id"], "u1");
    assert_eq!(entry["auth_mode"], "oidc");
    let credential = parse_credential(&std::fs::read(&path).unwrap()).unwrap();
    assert!(!credential.needs_refresh_at(now));
    assert!(credential.needs_refresh_at(now + chrono::Duration::seconds(3600)));
}

#[tokio::test]
async fn refresh_posts_refresh_grant_and_rotates_tokens() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut buf = vec![0u8; 8192];
        let mut request = String::new();
        loop {
            let n = socket.read(&mut buf).await.unwrap();
            request.push_str(&String::from_utf8_lossy(&buf[..n]));
            if let Some(head_end) = request.find("\r\n\r\n") {
                let length = request[..head_end]
                    .lines()
                    .find_map(|line| {
                        line.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .map(|v| v.trim().parse::<usize>().unwrap())
                    })
                    .unwrap_or(0);
                if request.len() >= head_end + 4 + length {
                    break;
                }
            }
        }
        let body = r#"{"access_token":"new-access","refresh_token":"r-new","expires_in":600}"#;
        let response = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        );
        socket.write_all(response.as_bytes()).await.unwrap();
        request
    });
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("auth.json");
    std::fs::write(&path, scoped(r#"{"key":"old","refresh_token":"r-old"}"#)).unwrap();
    refresh_tokens_at(
        &reqwest::Client::new(),
        &format!("http://{addr}/oauth2/token"),
        &path,
        "r-old",
    )
    .await
    .unwrap();
    let request = server.await.unwrap();
    assert!(request.contains("grant_type=refresh_token"));
    assert!(request.contains("refresh_token=r-old"));
    assert!(request.contains(&format!("client_id={OAUTH_CLIENT_ID}")));
    assert!(
        request
            .to_ascii_lowercase()
            .contains(&format!("user-agent: grok-cli/{}", cli_version()))
    );
    let credential = parse_credential(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(credential.access_token, "new-access");
    assert_eq!(credential.refresh_token.as_deref(), Some("r-new"));
}

#[test]
fn cli_version_env_override_is_a_single_token() {
    assert_eq!(cli_version_from(None), DEFAULT_CLI_VERSION);
    assert_eq!(cli_version_from(Some("  ")), DEFAULT_CLI_VERSION);
    assert_eq!(cli_version_from(Some("1.2 3")), DEFAULT_CLI_VERSION);
    assert_eq!(cli_version_from(Some(" 1.1.0 ")), "1.1.0");
}

#[test]
fn chat_proxy_headers_identify_as_grok_cli() {
    let mut headers = chat_proxy_identity_headers();
    headers.extend(chat_proxy_turn_headers("grok-4.6", "conv-1", "req-1"));
    let get = |name: &str| {
        headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    };
    let version = cli_version();
    assert_eq!(
        get("user-agent"),
        Some(format!("grok-cli/{version}").as_str())
    );
    assert_eq!(get("x-xai-token-auth"), Some("xai-grok-cli"));
    assert_eq!(get("x-grok-client-version"), Some(version.as_str()));
    assert_eq!(get("x-grok-client-identifier"), Some("grok-shell"));
    assert_eq!(get("x-grok-model-override"), Some("grok-4.6"));
    assert_eq!(get("x-grok-conv-id"), Some("conv-1"));
    assert_eq!(get("x-grok-req-id"), Some("req-1"));
    assert!(get("authorization").is_none());
}

#[test]
fn grok_home_prefers_env_then_home_then_user_profile() {
    assert_eq!(
        grok_home(
            Some("/tmp/grok-store".into()),
            Some("/home/me".into()),
            None
        ),
        Some(PathBuf::from("/tmp/grok-store"))
    );
    assert_eq!(
        grok_home(Some("".into()), Some("/home/me".into()), None),
        Some(PathBuf::from("/home/me/.grok"))
    );
    assert_eq!(
        grok_home(None, None, Some("C:\\Users\\jcode".into())),
        Some(PathBuf::from("C:\\Users\\jcode").join(".grok"))
    );
}

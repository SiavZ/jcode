// Purpose: Test issuer and URL rules, account separation, callback state, PKCE and token validation.
// Invariants: Reject mismatched issuers and bad token responses without mutating grants or exposing secrets.
// Outbound module/file tree:
// crates/jcode-base/src/mcp/oauth_part_03_tests.rs
// ├── crates/jcode-base/src/mcp/oauth.rs
// ├── crates/jcode-base/src/mcp/oauth/login.rs
// ├── crates/jcode-base/src/mcp/oauth/resource.rs
// ├── crates/jcode-base/src/mcp/oauth/token.rs
// ├── crates/jcode-base/src/mcp/oauth_discovery.rs
// ├── crates/jcode-base/src/mcp/oauth_part_01_tests.rs
// ├── crates/jcode-base/src/mcp/oauth_part_02_tests.rs
// ├── external: base64 [test]
// ├── external: serde_json [test]
// ├── external: sha2 [test]
// ├── external: std [test]
// ├── external: tokio [test]
// └── external: url [test]

#[tokio::test(flavor = "current_thread")]
async fn legacy_fallback_rejects_foreign_issuer_and_advertised_missing_metadata() {
    let _sandbox = Sandbox::new();
    let fixture = Fixture::new(Options {
        legacy: true,
        wrong_issuer: true,
        ..Default::default()
    })
    .await;
    assert!(discover(&fixture.resource()).await.is_err());
    // No metadata of either kind: a clear error, never guessed endpoints.
    let fixture = Fixture::new(Options {
        no_challenge: true,
        no_metadata: true,
        ..Default::default()
    })
    .await;
    let error = discover(&fixture.resource()).await.err().unwrap();
    assert!(format!("{error:#}").contains("neither OAuth protected-resource"));
    assert!(
        !fixture
            .state
            .lock()
            .unwrap()
            .requests
            .iter()
            .any(|(_, target, _)| target == "/register")
    );
    // A server that advertises resource_metadata must serve it: no fallback.
    let fixture = Fixture::new(Options {
        no_metadata: true,
        ..Default::default()
    })
    .await;
    let error = discover(&fixture.resource()).await.err().unwrap();
    assert!(format!("{error:#}").contains("protected-resource metadata"));
    assert!(
        !fixture
            .state
            .lock()
            .unwrap()
            .requests
            .iter()
            .any(|(_, target, _)| target == "/.well-known/oauth-authorization-server")
    );
}

#[tokio::test(flavor = "current_thread")]
async fn servers_sharing_a_url_keep_separate_credentials() {
    let _sandbox = Sandbox::new();
    let fixture = Fixture::new(Options {
        legacy: true,
        ..Default::default()
    })
    .await;
    let resource = fixture.resource();
    // A credential stored under the bare URL by an older version.
    seed(&resource, fixture.entry(false));
    let site_a = Target::server("site-a", &resource);
    let site_b = Target::server("site-b", &resource);
    assert_eq!(
        access_token_for(site_b).await.unwrap().as_deref(),
        Some("access-0"),
        "servers fall back to the legacy shared entry"
    );
    do_server_login(&fixture, "site-a", &LoginOptions::default())
        .await
        .unwrap();
    do_server_login(&fixture, "site-b", &LoginOptions::default())
        .await
        .unwrap();
    let token_a = access_token_for(site_a).await.unwrap();
    let token_b = access_token_for(site_b).await.unwrap();
    assert_eq!(token_a.as_deref(), Some("access-0"));
    assert_eq!(token_b.as_deref(), Some("access-0-2"));
    assert!(logout_for(site_a).unwrap());
    assert_eq!(access_token_for(site_a).await.unwrap(), None);
    assert!(
        stored(&resource).is_none(),
        "server logout clears the shared fallback too"
    );
    assert_eq!(
        access_token_for(site_b).await.unwrap().as_deref(),
        Some("access-0-2")
    );
    assert!(status_for(site_b).unwrap().logged_in);
}

#[tokio::test(flavor = "current_thread")]
async fn configured_client_skips_registration_and_parent_resource_is_accepted() {
    let _sandbox = Sandbox::new();
    let fixture = Fixture::new(Options {
        parent_resource: true,
        no_registration: true,
        user_token_type: true,
        ..Default::default()
    })
    .await;
    // Without a configured client the server cannot be used.
    let error = login_for(
        Target::server("slack", &fixture.resource()),
        &LoginOptions::default(),
        BrowserMode::Print,
        |_| panic!("no authorization URL without a client"),
    )
    .await
    .unwrap_err();
    assert!(format!("{error:#}").contains("oauth.clientId"));
    let port = {
        let probe = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        probe.local_addr().unwrap().port()
    };
    let options = LoginOptions {
        client_id: Some("test-public-client".into()),
        callback_port: Some(port),
    };
    let auth_url = do_server_login(&fixture, "slack", &options).await.unwrap();
    assert_eq!(
        query(&auth_url, "redirect_uri"),
        Some(format!("http://localhost:{port}/callback"))
    );
    assert_eq!(query(&auth_url, "resource"), Some(fixture.origin.clone()));
    let resource = fixture.resource();
    let entry = stored_for(Target::server("slack", &resource)).unwrap();
    assert_eq!(entry.resource, Some(fixture.origin.clone()));
    assert!(!entry.legacy_auth);
    assert_eq!(
        token_after_unauthorized_for(Target::server("slack", &resource), Some("access-0"))
            .await
            .unwrap()
            .as_deref(),
        Some("access-1")
    );
}

#[test]
fn canonical_resource_redacts_query_fragment_and_userinfo() {
    assert_eq!(
        canonical_resource("https://user:password@MCP.example.com/mcp/?token=secret#x"),
        "https://mcp.example.com/mcp"
    );
    assert_eq!(
        canonical_resource("https://MCP.example.com"),
        "https://mcp.example.com"
    );
    assert_eq!(canonical_resource("bad?secret=secret"), "");
    for opaque in ["mailto:user:secret@example.com", "data:text/plain,secret"] {
        assert_eq!(canonical_resource(opaque), "");
    }
}

#[test]
fn bearer_challenge_parser_respects_schemes_escaping_and_whitespace() {
    let header = r#"Basic scope="wrong", Bearer realm="a,b", RESOURCE_METADATA = "https://x.test/metadata", scope = "read write""#;
    assert_eq!(
        www_authenticate_param(header, "scope").as_deref(),
        Some("read write")
    );
    assert_eq!(
        www_authenticate_param(header, "resource_metadata").as_deref(),
        Some("https://x.test/metadata")
    );
    assert_eq!(
        www_authenticate_param(r#"Bearer realm="a\"b", scope=read"#, "scope").as_deref(),
        Some("read")
    );
    assert_eq!(www_authenticate_param("Bearer xscope=a", "scope"), None);
    assert_eq!(
        www_authenticate_param("Bearer scope=a, scope=b", "scope"),
        None
    );
    assert_eq!(
        www_authenticate_param(r#"Bearer scope="unterminated"#, "scope"),
        None
    );
    assert_eq!(
        www_authenticate_param(r#"Basic scope="secret""#, "scope"),
        None
    );
}

#[test]
fn url_policy_requires_https_except_explicit_loopback() {
    for allowed in [
        "https://mcp.example/mcp",
        "http://127.0.0.1:1234/mcp",
        "http://[::1]:1234/mcp",
        "http://localhost:1234/mcp",
    ] {
        assert!(validate_mcp_url(allowed).is_ok(), "{allowed}");
    }
    for rejected in [
        "http://mcp.example/mcp",
        "http://192.168.0.1/mcp",
        "http://localhost.evil/mcp",
        "file:///secret",
        "https://user:secret@mcp.example/mcp",
        "https://mcp.example/mcp#secret",
    ] {
        assert!(validate_mcp_url(rejected).is_err(), "{rejected}");
    }
    assert!(checked_url("http://127.0.0.1:1234/token", false).is_err());
    assert!(checked_url("https://localhost/token", false).is_err());
    assert!(
        !format!(
            "{:#}",
            validate_mcp_url("https://user:TOP-SECRET@mcp.example").unwrap_err()
        )
        .contains("TOP-SECRET")
    );
}

#[test]
fn metadata_discovery_preserves_issuer_path_and_priority() {
    let issuer = url::Url::parse("https://auth.example/tenant/v1").unwrap();
    assert_eq!(
        auth_metadata_urls(&issuer),
        vec![
            "https://auth.example/.well-known/oauth-authorization-server/tenant/v1",
            "https://auth.example/.well-known/openid-configuration/tenant/v1",
            "https://auth.example/tenant/v1/.well-known/openid-configuration",
        ]
    );
    assert_eq!(
        well_known(&issuer, "oauth-protected-resource"),
        vec![
            "https://auth.example/.well-known/oauth-protected-resource/tenant/v1",
            "https://auth.example/.well-known/oauth-protected-resource",
        ]
    );
}

fn metadata() -> AuthServerMetadata {
    serde_json::from_value(json!({
        "issuer":"https://auth.example", "authorization_endpoint":"https://auth.example/authorize",
        "token_endpoint":"https://auth.example/token", "code_challenge_methods_supported":["S256"]
    }))
    .unwrap()
}

#[test]
fn callback_checks_state_before_errors_and_exact_issuer() {
    let mut meta = metadata();
    assert_eq!(
        callback_result("/callback?error=TOP-SECRET&state=wrong", "state", &meta).unwrap(),
        None
    );
    assert_eq!(
        callback_result("/callback?error=TOP-SECRET", "state", &meta).unwrap(),
        None
    );
    for target in [
        "/wrong?code=a&state=state",
        "/callback?code=a&state=state&state=state",
        "/callback?code=a&code=b&state=state",
        "/callback?code=&state=state",
    ] {
        assert_eq!(callback_result(target, "state", &meta).unwrap(), None);
    }
    let error =
        callback_result("/callback?error=TOP-SECRET&state=state", "state", &meta).unwrap_err();
    assert!(!format!("{error:#}").contains("TOP-SECRET"));
    assert_eq!(
        callback_result("/callback?code=a&state=state", "state", &meta)
            .unwrap()
            .as_deref(),
        Some("a")
    );
    assert!(
        callback_result(
            "/callback?code=a&state=state&iss=https%3A%2F%2FAUTH.example",
            "state",
            &meta
        )
        .is_err()
    );
    meta.authorization_response_iss_parameter_supported = true;
    assert!(callback_result("/callback?code=a&state=state", "state", &meta).is_err());
    assert_eq!(
        callback_result(
            "/callback?code=a&state=state&iss=https%3A%2F%2Fauth.example",
            "state",
            &meta
        )
        .unwrap()
        .as_deref(),
        Some("a")
    );
}

#[test]
fn pkce_pair_is_random_s256() {
    let (verifier, challenge) = pkce_pair();
    assert_eq!(verifier.len(), 43);
    assert_eq!(
        challenge,
        URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
    );
    assert_ne!(verifier, pkce_pair().0);
}

#[test]
fn callback_accepts_issuer_with_trailing_slash() {
    let meta = metadata();
    assert_eq!(
        callback_result(
            "/callback?code=a&state=state&iss=https%3A%2F%2Fauth.example%2F",
            "state",
            &meta,
        )
        .unwrap()
        .as_deref(),
        Some("a")
    );
}

#[test]
fn callback_accepts_metadata_issuer_with_trailing_slash() {
    let mut meta = metadata();
    meta.issuer.push('/');
    assert_eq!(
        callback_result(
            "/callback?code=a&state=state&iss=https%3A%2F%2Fauth.example",
            "state",
            &meta,
        )
        .unwrap()
        .as_deref(),
        Some("a")
    );
}

#[test]
fn callback_rejects_different_issuer_path() {
    let meta = metadata();
    let error = callback_result(
        "/callback?code=a&state=state&iss=https%3A%2F%2Fauth.example%2Ftenant%2F",
        "state",
        &meta,
    )
    .unwrap_err();
    assert_eq!(error.to_string(), "OAuth callback issuer mismatch");
}

#[test]
fn freshness_is_overflow_safe_and_honors_skew() {
    let mut entry = StoredOAuth {
        access_token: Some("t".into()),
        ..Default::default()
    };
    assert!(is_fresh(&entry));
    entry.expires_at = Some(now_secs() + 10);
    assert!(!is_fresh(&entry));
    entry.expires_at = Some(i64::MIN);
    assert!(!is_fresh(&entry));
    entry.expires_at = Some(i64::MAX);
    assert!(is_fresh(&entry));
    entry.access_token = Some(String::new());
    assert!(!is_fresh(&entry));
}

#[test]
fn token_validation_is_atomic_and_debug_is_redacted() {
    let mut entry = StoredOAuth {
        access_token: Some("TOP-SECRET-ACCESS".into()),
        refresh_token: Some("TOP-SECRET-REFRESH".into()),
        client_secret: Some("TOP-SECRET-CLIENT".into()),
        token_endpoint: "https://auth.example/token?secret=TOP-SECRET".into(),
        ..Default::default()
    };
    for value in [
        json!({"access_token":"bad", "token_type":"not-bearer"}),
        json!({"access_token":"bad\r\nvalue", "token_type":"Bearer"}),
        json!({"access_token":"bad", "token_type":"Bearer", "expires_in":-1}),
        json!({"access_token":"bad", "token_type":"Bearer", "expires_in":i64::MAX}),
    ] {
        assert!(apply_token(&mut entry, serde_json::from_value(value).unwrap()).is_err());
        assert_eq!(entry.access_token.as_deref(), Some("TOP-SECRET-ACCESS"));
    }
    assert!(!format!("{entry:?}").contains("TOP-SECRET"));
}

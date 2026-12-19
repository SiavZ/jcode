// Purpose: Serve OAuth endpoints, simulate the browser callback and test client options and legacy fallback.
// Invariants: Respect segment boundaries in resource grants and select server-specific credentials before the shared URL key.
// Outbound module/file tree:
// crates/jcode-base/src/mcp/oauth_part_02_tests.rs
// ├── crates/jcode-base/src/mcp/oauth.rs
// ├── crates/jcode-base/src/mcp/oauth/login.rs
// ├── crates/jcode-base/src/mcp/oauth/token.rs
// ├── crates/jcode-base/src/mcp/oauth_discovery.rs
// ├── crates/jcode-base/src/mcp/oauth_part_01_tests.rs
// ├── crates/jcode-base/src/mcp/protocol.rs
// ├── external: anyhow [test]
// ├── external: reqwest [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tokio [test]
// └── external: url [test]
// Inbound consuming file tree:
// crates/jcode-base/src/mcp/oauth_part_02_tests.rs
// ├── crates/jcode-base/src/mcp/oauth_login_race_tests.rs
// ├── crates/jcode-base/src/mcp/oauth_part_01_tests.rs
// ├── crates/jcode-base/src/mcp/oauth_part_03_tests.rs
// ├── crates/jcode-base/src/mcp/oauth_part_04_tests.rs
// └── crates/jcode-base/src/mcp/oauth_tests.rs

fn route(
    origin: &str,
    method: &str,
    target: &str,
    headers: &str,
    body: &str,
    state: &mut State,
    options: &Options,
) -> String {
    let url = url::Url::parse(&format!("{origin}{target}")).unwrap();
    let path = url.path();
    let resource = if options.metadata_trailing_slash {
        format!("{origin}/mcp/")
    } else if options.parent_resource {
        origin.to_string()
    } else {
        format!("{origin}/mcp")
    };
    let issuer = if options.legacy {
        origin.to_string()
    } else {
        format!("{origin}/tenant")
    };
    if path == "/mcp" && method == "POST" {
        if state.refresh_count > 0
            && headers.contains(&format!("Bearer access-{}", state.refresh_count))
        {
            return json_response(json!({"jsonrpc":"2.0", "id":1, "result":{}}));
        }
        let challenge = if options.no_challenge {
            String::new()
        } else if options.legacy {
            // Atlassian's challenge: Bearer, but no resource_metadata.
            "WWW-Authenticate: Bearer realm=\"OAuth\", error=\"invalid_token\"\r\n".to_string()
        } else {
            format!(
                "WWW-Authenticate: Basic realm=\"ignored\"\r\nWWW-Authenticate: Bearer realm=\"a,b\", resource_metadata = \"{origin}/resource\", scope=\"read\"\r\n"
            )
        };
        return response("401 Unauthorized", &challenge, "{}");
    }
    if path == "/resource" || path == "/.well-known/oauth-protected-resource" {
        if options.no_metadata || options.legacy {
            return response("404 Not Found", "", "{}");
        }
        if options.metadata_redirect {
            return response(
                "302 Found",
                &format!("Location: {origin}/credential-sink\r\n"),
                "{}",
            );
        }
        return json_response(json!({
            "resource": if options.wrong_resource { "https://other.example/mcp".to_string() } else { resource },
            "authorization_servers": [issuer],
            "scopes_supported": ["metadata-scope"],
        }));
    }
    if path == "/.well-known/oauth-authorization-server/tenant"
        || path == "/.well-known/openid-configuration/tenant"
        || path == "/tenant/.well-known/openid-configuration"
        || (options.legacy && path == "/.well-known/oauth-authorization-server")
    {
        if options.oidc_append_only && path != "/tenant/.well-known/openid-configuration" {
            return response("404 Not Found", "", "{}");
        }
        let mut metadata = json!({
            "issuer": if options.wrong_issuer { format!("{origin}/attacker") } else { issuer },
            "authorization_endpoint": format!("{origin}/authorize"),
            "token_endpoint": format!("{origin}/token"),
            "registration_endpoint": format!("{origin}/register"),
            "scopes_supported": ["excessive-global-scope"],
            "code_challenge_methods_supported": [if options.plain_pkce { "plain" } else { "S256" }],
            "authorization_response_iss_parameter_supported": !options.legacy,
            "token_endpoint_auth_methods_supported": ["none"],
        });
        if options.no_registration {
            metadata["registration_endpoint"] = Value::Null;
            metadata["token_endpoint_auth_methods_supported"] = json!(["client_secret_post"]);
        }
        return json_response(metadata);
    }
    if path == "/register" && method == "POST" {
        assert!(
            !options.no_registration,
            "configured client must not register"
        );
        let value: Value = serde_json::from_str(body).unwrap();
        assert_eq!(value["token_endpoint_auth_method"], "none");
        assert_eq!(
            value["grant_types"],
            json!(["authorization_code", "refresh_token"])
        );
        state.registration_redirect = value["redirect_uris"][0].as_str().map(str::to_owned);
        return json_response(
            json!({"client_id":"test-public-client", "token_endpoint_auth_method":"none"}),
        );
    }
    if path == "/authorize" && method == "GET" {
        let values: BTreeMap<_, _> = url
            .query_pairs()
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect();
        assert_eq!(values.get("client_id").unwrap(), "test-public-client");
        assert_eq!(values.get("response_type").unwrap(), "code");
        assert_eq!(values.get("code_challenge_method").unwrap(), "S256");
        if options.legacy {
            assert_eq!(values.get("resource"), None);
        } else {
            assert_eq!(values.get("resource").unwrap(), &resource);
        }
        if options.no_registration {
            state.registration_redirect = values.get("redirect_uri").cloned();
        }
        assert_eq!(
            values.get("redirect_uri"),
            state.registration_redirect.as_ref()
        );
        state.challenge = values.get("code_challenge").cloned();
        state.authorization_state = values.get("state").cloned();
        let mut callback = url::Url::parse(values.get("redirect_uri").unwrap()).unwrap();
        callback
            .query_pairs_mut()
            .append_pair("code", "one-time-auth-code")
            .append_pair("state", values.get("state").unwrap());
        if !options.legacy {
            callback.query_pairs_mut().append_pair("iss", &issuer);
        }
        return response("303 See Other", &format!("Location: {callback}\r\n"), "{}");
    }
    if path == "/token" && method == "POST" {
        if options.token_redirect {
            return response(
                "307 Temporary Redirect",
                &format!("Location: {origin}/credential-sink?secret=REFLECTED-SECRET\r\n"),
                "REFLECTED-SECRET",
            );
        }
        if options.token_error {
            return response(
                "400 Bad Request",
                "",
                "{\"error_description\":\"REFLECTED-SECRET refresh-0 client-secret\"}",
            );
        }
        if options.invalid_token {
            return json_response(
                json!({"access_token":"REFLECTED-SECRET", "token_type":"unexpected"}),
            );
        }
        let values: BTreeMap<_, _> = url::form_urlencoded::parse(body.as_bytes())
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect();
        if options.legacy {
            assert_eq!(values.get("resource"), None);
        } else {
            assert_eq!(values.get("resource").unwrap(), &resource);
        }
        assert_eq!(values.get("client_id").unwrap(), "test-public-client");
        if values.get("grant_type").map(String::as_str) == Some("authorization_code") {
            assert_eq!(values.get("code").unwrap(), "one-time-auth-code");
            assert_eq!(
                values.get("redirect_uri"),
                state.registration_redirect.as_ref()
            );
            let verifier = values.get("code_verifier").unwrap();
            assert_eq!(
                Some(URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))),
                state.challenge
            );
            state.code_exchanges += 1;
            let token_type = if options.user_token_type {
                "user"
            } else {
                "Bearer"
            };
            // Later logins (other configured servers) get distinct tokens.
            let access = match state.code_exchanges {
                1 => "access-0".to_string(),
                n => format!("access-0-{n}"),
            };
            return json_response(
                json!({"access_token":access, "refresh_token":"refresh-0", "token_type":token_type, "expires_in":3600, "scope":"read"}),
            );
        }
        assert_eq!(values.get("grant_type").unwrap(), "refresh_token");
        assert_eq!(
            values.get("refresh_token").unwrap(),
            &state.accepted_refresh
        );
        state.refresh_count += 1;
        let number = state.refresh_count;
        let access = if options.same_access_token {
            "access-0".to_string()
        } else {
            format!("access-{number}")
        };
        let mut token = json!({"access_token":access, "token_type":"bearer", "expires_in":3600});
        if !options.no_new_refresh_token {
            state.accepted_refresh = format!("refresh-{number}");
            token["refresh_token"] = json!(state.accepted_refresh);
        }
        return json_response(token);
    }
    if path == "/credential-sink" {
        panic!("OAuth followed a redirect with credentials");
    }
    response("404 Not Found", "", "{}")
}

async fn browser_login(auth_url: String, inject_bad_callbacks: bool) -> Result<()> {
    let url = url::Url::parse(&auth_url)?;
    let query: BTreeMap<_, _> = url
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    let callback = url::Url::parse(query.get("redirect_uri").unwrap())?;
    let client = http()?;
    if inject_bad_callbacks {
        let state = query.get("state").unwrap();
        for target in [
            "/callback?error=REFLECTED-SECRET&state=wrong".to_string(),
            format!("/callback?code=bad&state={state}&state=duplicate"),
            format!("/not-callback?code=bad&state={state}"),
            "/callback?code=bad".to_string(),
        ] {
            let mut bad = callback.clone();
            bad.set_path(target.split('?').next().unwrap());
            bad.set_query(target.split_once('?').map(|(_, query)| query));
            assert_eq!(
                client.get(bad).send().await?.status(),
                reqwest::StatusCode::BAD_REQUEST
            );
        }
        let mut bad = callback.clone();
        bad.query_pairs_mut()
            .append_pair("state", state)
            .append_pair("code", "bad");
        assert_eq!(
            client.post(bad).send().await?.status(),
            reqwest::StatusCode::BAD_REQUEST
        );
    }
    let authorization = client.get(auth_url).send().await?;
    assert_eq!(authorization.status(), reqwest::StatusCode::SEE_OTHER);
    let location = authorization
        .headers()
        .get(reqwest::header::LOCATION)
        .unwrap()
        .to_str()?;
    assert_eq!(
        client.get(location).send().await?.status(),
        reqwest::StatusCode::OK
    );
    Ok(())
}

async fn do_login(fixture: &Fixture, inject_bad_callbacks: bool) -> Result<()> {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    let resource = fixture.resource();
    let login = login(&resource, BrowserMode::Print, move |auth_url| {
        let auth_url = auth_url.to_string();
        tokio::spawn(async move {
            let _ = sender.send(browser_login(auth_url, inject_bad_callbacks).await);
        });
    });
    tokio::time::timeout(Duration::from_secs(10), login).await??;
    receiver.await??;
    Ok(())
}

/// Login for one configured server, returning the authorization URL used.
async fn do_server_login(
    fixture: &Fixture,
    server: &str,
    options: &LoginOptions,
) -> Result<url::Url> {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    let resource = fixture.resource();
    let login = login_for(
        Target::server(server, &resource),
        options,
        BrowserMode::Print,
        move |auth_url| {
            let auth_url = auth_url.to_string();
            tokio::spawn(async move {
                let result = browser_login(auth_url.clone(), false).await;
                let _ = sender.send(result.map(|()| auth_url));
            });
        },
    );
    tokio::time::timeout(Duration::from_secs(10), login).await??;
    Ok(url::Url::parse(&receiver.await??)?)
}

fn query(url: &url::Url, key: &str) -> Option<String> {
    url.query_pairs()
        .find(|(name, _)| name == key)
        .map(|(_, value)| value.into_owned())
}

#[test]
fn parent_resource_coverage_is_same_origin_and_segment_bounded() {
    for (granted, requested) in [
        ("https://mcp.slack.com", "https://mcp.slack.com/mcp"),
        ("https://mcp.slack.com/", "https://mcp.slack.com/mcp"),
        ("https://a.example/v1", "https://a.example/v1/mcp"),
        ("https://a.example/mcp", "https://a.example/mcp/"),
    ] {
        assert!(resource_covers(granted, requested), "{granted} {requested}");
    }
    for (granted, requested) in [
        ("https://a.example/mc", "https://a.example/mcp"),
        ("https://a.example/mcp", "https://a.example"),
        ("https://a.example", "https://b.example/mcp"),
        ("http://a.example", "https://a.example/mcp"),
        ("https://a.example:8443", "https://a.example/mcp"),
        ("bad", "https://a.example/mcp"),
    ] {
        assert!(
            !resource_covers(granted, requested),
            "{granted} {requested}"
        );
    }
}

#[test]
fn server_targets_use_own_key_then_legacy_url_key() {
    let url = "https://user:secret@mcp.example/v1/mcp/?token=x";
    assert_eq!(Target::url(url).keys(), vec!["https://mcp.example/v1/mcp"]);
    assert_eq!(
        Target::server("site-a", url).keys(),
        vec![
            "https://mcp.example/v1/mcp#server=site-a",
            "https://mcp.example/v1/mcp",
        ]
    );
}

#[test]
fn slack_user_token_type_is_accepted_as_bearer() {
    let mut entry = StoredOAuth::default();
    let token = serde_json::from_value(json!({"access_token":"xoxp-1", "token_type":"user"}));
    apply_token(&mut entry, token.unwrap()).unwrap();
    assert_eq!(entry.access_token.as_deref(), Some("xoxp-1"));
}

#[test]
fn login_options_read_claude_code_oauth_config() {
    let config: crate::mcp::McpServerConfig = serde_json::from_value(json!({
        "type": "http",
        "url": "https://mcp.slack.com/mcp",
        "oauth": {"clientId": " 1601185624273.8899143856786 ", "callbackPort": 3118}
    }))
    .unwrap();
    let options = LoginOptions::from_config(config.oauth.as_ref());
    assert_eq!(
        options.client_id.as_deref(),
        Some("1601185624273.8899143856786")
    );
    assert_eq!(options.callback_port, Some(3118));
    let empty = crate::mcp::McpOAuthConfig {
        client_id: Some(" ".into()),
        callback_port: Some(0),
    };
    let options = LoginOptions::from_config(Some(&empty));
    assert!(options.client_id.is_none() && options.callback_port.is_none());
}

#[tokio::test(flavor = "current_thread")]
async fn legacy_server_without_resource_metadata_logs_in_against_origin() {
    let _sandbox = Sandbox::new();
    let fixture = Fixture::new(Options {
        legacy: true,
        ..Default::default()
    })
    .await;
    let auth_url = do_server_login(&fixture, "site-a", &LoginOptions::default())
        .await
        .unwrap();
    assert_eq!(query(&auth_url, "resource"), None);
    assert_eq!(query(&auth_url, "scope"), None);
    let state = fixture.state.lock().unwrap();
    let paths = state
        .requests
        .iter()
        .map(|(_, target, _)| target.as_str())
        .collect::<Vec<_>>();
    let expected = [
        "/mcp",
        "/.well-known/oauth-protected-resource/mcp",
        "/.well-known/oauth-protected-resource",
        "/.well-known/oauth-authorization-server",
        "/register",
    ];
    assert_eq!(&paths[..expected.len()], &expected);
    drop(state);
    let resource = fixture.resource();
    let entry = stored_for(Target::server("site-a", &resource)).unwrap();
    assert!(entry.legacy_auth);
    // Refresh also omits `resource`, which the fixture asserts.
    assert_eq!(
        token_after_unauthorized_for(Target::server("site-a", &resource), Some("access-0"))
            .await
            .unwrap()
            .as_deref(),
        Some("access-1")
    );
}

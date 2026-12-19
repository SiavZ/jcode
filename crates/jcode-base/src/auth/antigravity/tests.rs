// Purpose: Exercise CLI delegation, OAuth parameters and Code Assist fallback using a local process and HTTP fixtures.
// Invariants: Preserve legacy tokens during CLI login and try the next project endpoint after malformed responses.
// Outbound module/file tree:
// crates/jcode-base/src/auth/antigravity/tests.rs
// ├── crates/jcode-base/src/auth/antigravity.rs
// ├── crates/jcode-base/src/auth/antigravity/cli.rs
// ├── crates/jcode-base/src/auth/antigravity/login.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: jcode_env [test]
// ├── external: reqwest [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// ├── external: tokio [test]
// └── external: urlencoding [test]
use super::*;
use crate::storage::lock_test_env;

#[test]
fn official_cli_override_is_authoritative_and_ignores_tokens() {
    let _guard = lock_test_env();
    let previous = jcode_env::var_os("JCODE_ANTIGRAVITY_CLI");
    let dir = tempfile::tempdir().unwrap();
    crate::env::set_var("JCODE_ANTIGRAVITY_CLI", dir.path().join("missing-agy"));
    assert!(!official_cli_available());
    crate::env::set_var("JCODE_ANTIGRAVITY_CLI", std::env::current_exe().unwrap());
    assert!(official_cli_available());
    crate::env::set_var("JCODE_ANTIGRAVITY_CLI", dir.path());
    assert!(!official_cli_available(), "a directory is not a CLI");
    match previous {
        Some(value) => crate::env::set_var("JCODE_ANTIGRAVITY_CLI", value),
        None => crate::env::remove_var("JCODE_ANTIGRAVITY_CLI"),
    }
}

#[tokio::test]
async fn official_login_rejects_no_browser_before_launching() {
    let error = login_official_cli(true).await.unwrap_err().to_string();
    assert!(error.contains("--no-browser"));
    assert!(error.contains("agy acp --login"));
}

#[cfg(unix)]
#[tokio::test]
async fn official_login_invokes_acp_login_and_preserves_legacy_tokens() {
    use std::os::unix::fs::PermissionsExt;
    let _guard = lock_test_env();
    let dir = tempfile::tempdir().unwrap();
    let previous_cli = jcode_env::var_os("JCODE_ANTIGRAVITY_CLI");
    let previous_home = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", dir.path());
    let legacy = tokens_path().unwrap();
    std::fs::write(&legacy, "legacy credentials remain untouched").unwrap();
    let cli = dir.path().join("agy");
    std::fs::write(
        &cli,
        "#!/bin/sh\n[ \"$#\" = 2 ] && [ \"$1\" = acp ] && [ \"$2\" = --login ]\n",
    )
    .unwrap();
    std::fs::set_permissions(&cli, std::fs::Permissions::from_mode(0o700)).unwrap();
    crate::env::set_var("JCODE_ANTIGRAVITY_CLI", &cli);
    login_official_cli(false).await.unwrap();
    assert_eq!(
        std::fs::read_to_string(&legacy).unwrap(),
        "legacy credentials remain untouched"
    );
    std::fs::write(&cli, "#!/bin/sh\nexit 7\n").unwrap();
    assert!(
        login_official_cli(false)
            .await
            .unwrap_err()
            .to_string()
            .contains("failed")
    );
    match previous_cli {
        Some(value) => crate::env::set_var("JCODE_ANTIGRAVITY_CLI", value),
        None => crate::env::remove_var("JCODE_ANTIGRAVITY_CLI"),
    }
    match previous_home {
        Some(value) => crate::env::set_var("JCODE_HOME", value),
        None => crate::env::remove_var("JCODE_HOME"),
    }
}

#[test]
fn build_auth_url_includes_antigravity_scope_and_redirect() {
    let _guard = lock_test_env();
    crate::env::set_var(
        CLIENT_ID_ENV,
        "test-antigravity-client-id.apps.googleusercontent.com",
    );
    let url = build_auth_url(
        "http://127.0.0.1:51121/oauth-callback",
        "challenge",
        "state",
    )
    .expect("build auth url");
    assert!(url.contains("client_id=test-antigravity-client-id.apps.googleusercontent.com"));
    assert!(url.contains("redirect_uri=http%3A%2F%2F127.0.0.1%3A51121%2Foauth-callback"));
    assert!(url.contains("code_challenge=challenge"));
    assert!(url.contains("state=state"));
    assert!(url.contains("cloud-platform"));
    assert!(url.contains("experimentsandconfigs"));
    crate::env::remove_var(CLIENT_ID_ENV);
}

#[test]
fn build_auth_url_uses_default_client_id_when_env_missing() {
    let _guard = lock_test_env();
    crate::env::remove_var(CLIENT_ID_ENV);
    let url = build_auth_url(
        "http://127.0.0.1:51121/oauth-callback",
        "challenge",
        "state",
    )
    .expect("missing env should use built-in client id");
    assert!(url.contains(&format!(
        "client_id={}",
        urlencoding::encode(ANTIGRAVITY_CLIENT_ID)
    )));
}

#[test]
fn blank_env_vars_fall_back_to_built_in_credentials() {
    let _guard = lock_test_env();
    crate::env::set_var(CLIENT_ID_ENV, "   ");
    crate::env::set_var(CLIENT_SECRET_ENV, "   ");

    assert_eq!(antigravity_client_id(), ANTIGRAVITY_CLIENT_ID);
    assert_eq!(antigravity_client_secret(), ANTIGRAVITY_CLIENT_SECRET);

    crate::env::remove_var(CLIENT_ID_ENV);
    crate::env::remove_var(CLIENT_SECRET_ENV);
}

#[test]
fn redirect_uri_uses_ipv4_loopback() {
    assert_eq!(
        redirect_uri(DEFAULT_PORT),
        "http://127.0.0.1:51121/oauth-callback"
    );
}

#[test]
fn client_metadata_uses_backend_accepted_platform() {
    assert_eq!(metadata_platform(), "PLATFORM_UNSPECIFIED");
    assert!(client_metadata_header().contains("\"platform\":\"PLATFORM_UNSPECIFIED\""));
}

#[test]
fn project_lookup_request_matches_legacy_bytes_and_builder_owns_body() {
    let legacy = serde_json::json!({
        "metadata": {
            "ideType": "ANTIGRAVITY",
            "platform": metadata_platform(),
            "pluginType": "GEMINI"
        }
    });
    let expected = serde_json::to_vec(&legacy).expect("serialize legacy metadata");
    assert_eq!(
        expected,
        br#"{"metadata":{"ideType":"ANTIGRAVITY","platform":"PLATFORM_UNSPECIFIED","pluginType":"GEMINI"}}"#
    );
    let client = reqwest::Client::new();
    let builder = {
        let platform = metadata_platform().to_owned();
        let body = project_lookup_request(&platform);
        assert!(std::ptr::eq(body.metadata.platform, platform.as_str()));
        assert_eq!(serde_json::to_vec(&body).unwrap(), expected);
        client
            .post("http://localhost/v1internal:loadCodeAssist")
            .json(&body)
    };
    let request = builder.build().expect("build request after metadata drops");
    assert_eq!(
        request.body().and_then(reqwest::Body::as_bytes),
        Some(expected.as_slice())
    );
}

#[test]
fn project_lookup_tries_configured_endpoint_first() {
    let endpoints = project_lookup_endpoints("https://configured.example.com");
    assert_eq!(endpoints[0], "https://configured.example.com");
    // The fixed fallback list still follows, unchanged and deduplicated.
    assert_eq!(endpoints.len(), 1 + LOAD_ENDPOINTS.len());
    for fallback in LOAD_ENDPOINTS {
        assert!(endpoints.contains(&fallback.to_string()));
    }
}

#[test]
fn project_lookup_deduplicates_when_configured_endpoint_is_already_a_fallback() {
    let configured = LOAD_ENDPOINTS[0];
    let endpoints = project_lookup_endpoints(configured);
    assert_eq!(endpoints[0], configured);
    assert_eq!(endpoints.len(), LOAD_ENDPOINTS.len());
    assert_eq!(
        endpoints
            .iter()
            .filter(|endpoint| *endpoint == configured)
            .count(),
        1
    );
}

/// Bind a one-shot local HTTP server that replies to every connection
/// with `body` (a full raw HTTP response, status line included), and
/// return its `http://127.0.0.1:<port>` base URL. Used to exercise
/// [`fetch_project_id_from_endpoints`]'s fallback behavior against
/// specific malformed/unexpected responses without touching the real
/// Cloud Code hosts.
async fn spawn_one_shot_http_server(body: &'static str) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind local test server");
    let addr = listener.local_addr().expect("local addr");
    tokio::spawn(async move {
        if let Ok((mut stream, _)) = listener.accept().await {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            let mut buf = [0u8; 4096];
            // Drain the request so the client isn't left waiting on a
            // half-closed connection before we reply.
            let _ = stream.read(&mut buf).await;
            let _ = stream.write_all(body.as_bytes()).await;
            let _ = stream.shutdown().await;
        }
    });
    format!("http://{addr}")
}

#[tokio::test]
async fn fetch_project_id_falls_back_past_a_response_that_is_not_valid_json() {
    // First candidate: HTTP 200 but a body that isn't valid
    // `loadCodeAssist` JSON (e.g. an HTML error page from a
    // misconfigured endpoint). This must not abort the whole lookup;
    // it must be recorded as an error and the loop must continue to
    // the next candidate, which resolves the project normally.
    let bad_json_endpoint = spawn_one_shot_http_server(
        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 13\r\nConnection: close\r\n\r\n<html>oops</html>",
    )
    .await;
    let good_endpoint = spawn_one_shot_http_server(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{\"cloudaicompanionProject\":\"proj-from-fallback\"}",
    )
    .await;

    let project =
        fetch_project_id_from_endpoints("test-access-token", &[bad_json_endpoint, good_endpoint])
            .await
            .expect("fallback endpoint should resolve the project");

    assert_eq!(project, "proj-from-fallback");
}

#[tokio::test]
async fn fetch_project_id_fails_with_all_errors_when_every_endpoint_is_bad() {
    let bad_json_endpoint = spawn_one_shot_http_server(
        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nConnection: close\r\n\r\nnot json",
    )
    .await;

    let err = fetch_project_id_from_endpoints("test-access-token", &[bad_json_endpoint])
        .await
        .expect_err("no endpoint returned a usable project id");
    let message = err.to_string();
    assert!(
        message.contains("failed to parse loadCodeAssist response"),
        "unexpected error message: {message}"
    );
}

#[test]
fn extract_project_id_supports_string_or_object() {
    assert_eq!(
        extract_project_id(Some(serde_json::Value::String("proj-123".to_string()))),
        Some("proj-123".to_string())
    );
    assert_eq!(
        extract_project_id(Some(serde_json::json!({ "id": "proj-456" }))),
        Some("proj-456".to_string())
    );
    assert_eq!(
        extract_project_id(Some(serde_json::json!({ "id": "   " }))),
        None
    );
}

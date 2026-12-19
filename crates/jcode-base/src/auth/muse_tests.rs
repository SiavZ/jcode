// Purpose: Provide a loopback server and check challenge validation, redaction, storage permissions and usage display.
// Invariants: Isolate opt-in and endpoints and reject tampered credentials and invalid usage values.
// Outbound module/file tree:
// crates/jcode-base/src/auth/muse_tests.rs
// ├── crates/jcode-base/src/auth/muse.rs
// ├── crates/jcode-base/src/auth/muse/device.rs
// ├── crates/jcode-base/src/auth/muse/store.rs
// ├── crates/jcode-base/src/auth/muse_tests/polling.rs
// ├── crates/jcode-base/src/auth/muse_tests/refresh.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/env.rs
// ├── external: chrono [test]
// ├── external: jcode_env [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

struct StubServer {
    base_url: String,
    bodies: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    handle: tokio::task::JoinHandle<()>,
}

impl StubServer {
    async fn shutdown(self) {
        self.handle.abort();
        let _ = &self.base_url;
        let _ = &self.bodies;
    }
}

async fn read_http_body(stream: &mut tokio::net::TcpStream) -> String {
    let mut reader = BufReader::new(stream);
    let mut content_length = 0usize;
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        let trimmed = line.trim();
        if trimmed.is_empty() {
            break;
        }
        if let Some((key, value)) = trimmed.split_once(':')
            && key.trim().eq_ignore_ascii_case("content-length")
        {
            content_length = value.trim().parse().unwrap_or(0);
        }
    }
    let mut body = vec![0u8; content_length];
    if content_length > 0 {
        reader.read_exact(&mut body).await.unwrap();
    }
    String::from_utf8(body).unwrap()
}

/// Serve `responses` in order on loopback, capturing request bodies.
async fn start_stub(responses: Vec<(u16, String)>) -> StubServer {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}", listener.local_addr().unwrap());
    let bodies = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let captured = bodies.clone();
    let handle = tokio::spawn(async move {
        for (status, body) in responses {
            let Ok((mut stream, _)) = listener.accept().await else {
                return;
            };
            let request_body = read_http_body(&mut stream).await;
            captured.lock().unwrap().push(request_body);
            let response = format!(
                "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(response.as_bytes()).await;
        }
    });
    StubServer {
        base_url,
        bodies,
        handle,
    }
}

fn last_body(server: &StubServer) -> String {
    server
        .bodies
        .lock()
        .unwrap()
        .last()
        .cloned()
        .unwrap_or_default()
}

fn sandbox_with_opt_in() -> (crate::auth::test_sandbox::AuthTestSandbox, Option<String>) {
    let sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().expect("sandbox");
    let previous = jcode_env::var(EXPERIMENTAL_ENV_VAR).ok();
    crate::env::set_var(EXPERIMENTAL_ENV_VAR, "1");
    (sandbox, previous)
}

fn use_stub(server: &StubServer) -> TestEndpointGuard {
    set_test_endpoints(&server.base_url, &server.base_url)
}

fn restore_opt_in(previous: Option<String>) {
    if let Some(value) = previous {
        crate::env::set_var(EXPERIMENTAL_ENV_VAR, value);
    } else {
        crate::env::remove_var(EXPERIMENTAL_ENV_VAR);
    }
}

fn device_json(device_code: &str, verification_uri: &str) -> String {
    serde_json::json!({
        "device_code": device_code,
        "user_code": "ABCD-1234",
        "verification_uri": verification_uri,
        "expires_in": 900,
        "interval": 5,
    })
    .to_string()
}

fn mint_json(api_key: &str, subs_active: Option<bool>, require_payment: Option<bool>) -> String {
    let mut value = serde_json::json!({
        "api_key": api_key,
        "base_url": EXPECTED_API_BASE_URL,
        "user_email": "user@example.com",
    });
    if let Some(active) = subs_active {
        value["is_subs_active"] = serde_json::json!(active);
    }
    if let Some(required) = require_payment {
        value["require_payment"] = serde_json::json!(required);
    }
    value.to_string()
}

fn challenge_for(base_url: &str) -> DeviceChallenge {
    DeviceChallenge {
        device_code: "dev-code-1".to_string(),
        user_code: "ABCD-1234".to_string(),
        verification_uri: format!("{base_url}/verify"),
        verification_uri_complete: None,
        expires_in: 900,
        interval: 5,
    }
}

#[tokio::test]
async fn begin_login_parses_loopback_challenge() {
    let (_sandbox, previous) = sandbox_with_opt_in();
    let server = start_stub(vec![(
        200,
        device_json("dev-code-1", "https://auth.meta.com/device"),
    )])
    .await;
    let _endpoints = use_stub(&server);
    let client = http_client().unwrap();

    let challenge = begin_login(&client).await.expect("begin login");
    assert_eq!(challenge.device_code, "dev-code-1");
    assert_eq!(challenge.user_code, "ABCD-1234");
    assert_eq!(challenge.expires_in, 900);
    assert_eq!(challenge.interval, 5);
    assert!(last_body(&server).contains("client_id=1031625952748946"));

    server.shutdown().await;
    restore_opt_in(previous);
}

#[tokio::test]
async fn begin_login_wrong_type_body_leaks_no_values() {
    let (_sandbox, previous) = sandbox_with_opt_in();
    // Well-typed strings where numbers belong: serde's error would name
    // the offending value; assert it never surfaces.
    let body = r#"{"device_code":"dev-x","user_code":"U","verification_uri":"https://auth.meta.com/device","expires_in":"SECRET-NUMBER","interval":"SECRET-INTERVAL"}"#.to_string();
    let server = start_stub(vec![(200, body)]).await;
    let _endpoints = use_stub(&server);
    let client = http_client().unwrap();

    let err = begin_login(&client)
        .await
        .expect_err("wrong types must fail");
    let message = format!("{err:#}");
    assert!(message.contains("expected shape"), "{message}");
    assert!(!message.contains("SECRET-NUMBER"), "{message}");
    assert!(!message.contains("SECRET-INTERVAL"), "{message}");

    server.shutdown().await;
    restore_opt_in(previous);
}

#[tokio::test]
async fn begin_login_clamps_numbers_like_launcher() {
    let (_sandbox, previous) = sandbox_with_opt_in();
    let body = serde_json::json!({
        "device_code": "dev-code-2",
        "user_code": "WXYZ-9999",
        "verification_uri": "https://auth.meta.com/device",
        "expires_in": 5,
        "interval": 0,
    })
    .to_string();
    let server = start_stub(vec![(200, body)]).await;
    let _endpoints = use_stub(&server);
    let client = http_client().unwrap();

    let challenge = begin_login(&client).await.expect("begin login");
    assert_eq!(challenge.expires_in, 60);
    assert_eq!(challenge.interval, 5);

    server.shutdown().await;
    restore_opt_in(previous);
}

#[tokio::test]
async fn begin_login_rejects_non_first_party_verification_url() {
    let (_sandbox, previous) = sandbox_with_opt_in();
    let server = start_stub(vec![(
        200,
        device_json("dev-code-3", "http://evil.example/device"),
    )])
    .await;
    let _endpoints = use_stub(&server);
    let client = http_client().unwrap();

    let err = begin_login(&client)
        .await
        .expect_err("must reject evil URL");
    let message = format!("{err:#}");
    assert!(message.contains("first-party"), "{message}");
    assert!(!message.contains("evil.example"), "{message}");

    server.shutdown().await;
    restore_opt_in(previous);
}

#[tokio::test]
async fn begin_login_rejects_missing_codes() {
    let (_sandbox, previous) = sandbox_with_opt_in();
    let body = serde_json::json!({
        "device_code": "",
        "user_code": "",
        "verification_uri": "https://auth.meta.com/device",
    })
    .to_string();
    let server = start_stub(vec![(200, body)]).await;
    let _endpoints = use_stub(&server);
    let client = http_client().unwrap();

    begin_login(&client)
        .await
        .expect_err("must reject empty codes");

    server.shutdown().await;
    restore_opt_in(previous);
}

#[tokio::test]
async fn begin_login_requires_opt_in() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().expect("sandbox");
    let previous = jcode_env::var(EXPERIMENTAL_ENV_VAR).ok();
    crate::env::remove_var(EXPERIMENTAL_ENV_VAR);
    let client = http_client().unwrap();

    let err = begin_login(&client).await.expect_err("must require opt-in");
    assert!(format!("{err:#}").contains("experimental"), "{err:?}");

    restore_opt_in(previous);
}

#[test]
fn credentials_debug_redacts_secrets() {
    let credentials = MuseCredentials {
        api_key: "LLM_SUPER_SECRET_KEY".to_string(),
        access_token: "dca-super-secret-token".to_string(),
        base_url: EXPECTED_API_BASE_URL.to_string(),
        user_email: Some("user@example.com".to_string()),
        user_full_name: None,
        is_subs_active: true,
        minted_at_ms: 1,
        subs_usage: None,
    };
    let rendered = format!("{credentials:?}");
    assert!(!rendered.contains("LLM_SUPER_SECRET_KEY"), "{rendered}");
    assert!(!rendered.contains("dca-super-secret-token"), "{rendered}");
    assert!(rendered.contains("[REDACTED]"), "{rendered}");
}

#[test]
fn load_rejects_tampered_stored_credentials() {
    let (_sandbox, previous) = sandbox_with_opt_in();
    // Well-formed active record loads fine.
    let mut credentials = MuseCredentials {
        api_key: "LLM_GOOD_KEY".to_string(),
        access_token: "dca-good".to_string(),
        base_url: EXPECTED_API_BASE_URL.to_string(),
        user_email: None,
        user_full_name: None,
        is_subs_active: true,
        minted_at_ms: 1,
        subs_usage: None,
    };
    save_credentials(&credentials).expect("save");
    load_credentials().expect("load good record");

    // Wrong base URL must not load (never route to an arbitrary host).
    credentials.base_url = "https://evil.example/v1".to_string();
    assert!(
        validate_stored_credentials(&credentials).is_err(),
        "wrong base_url must fail validation"
    );
    // Inactive subscription must not load.
    credentials.base_url = EXPECTED_API_BASE_URL.to_string();
    credentials.is_subs_active = false;
    assert!(
        validate_stored_credentials(&credentials).is_err(),
        "inactive subscription must fail validation"
    );
    // Multi-line secrets must not load.
    credentials.is_subs_active = true;
    credentials.api_key = "line1\nline2".to_string();
    assert!(
        validate_stored_credentials(&credentials).is_err(),
        "multi-line api key must fail validation"
    );
    restore_opt_in(previous);
}

#[test]
fn device_challenge_debug_redacts_device_code() {
    let challenge = DeviceChallenge {
        device_code: "dev-super-secret".to_string(),
        user_code: "ABCD-1234".to_string(),
        verification_uri: "https://auth.meta.com/device".to_string(),
        verification_uri_complete: None,
        expires_in: 900,
        interval: 5,
    };
    let rendered = format!("{challenge:?}");
    assert!(!rendered.contains("dev-super-secret"), "{rendered}");
    assert!(rendered.contains("ABCD-1234"), "{rendered}");
    assert!(rendered.contains("[REDACTED]"), "{rendered}");
}

#[test]
fn save_load_clear_roundtrip_with_owner_only_file() {
    let (_sandbox, previous) = sandbox_with_opt_in();
    let credentials = MuseCredentials {
        api_key: "LLM_ROUNDTRIP_KEY".to_string(),
        access_token: "dca-roundtrip".to_string(),
        base_url: EXPECTED_API_BASE_URL.to_string(),
        user_email: None,
        user_full_name: None,
        is_subs_active: true,
        minted_at_ms: chrono::Utc::now().timestamp_millis(),
        subs_usage: Some(SubsUsage {
            window_used_percent: Some(12.0),
            window_duration_mins: Some(300),
            window_resets_at: None,
            weekly_used_percent: Some(34.0),
            weekly_resets_at: None,
            tier: Some("pro".to_string()),
        }),
    };
    save_credentials(&credentials).expect("save");
    assert!(has_cached_auth());

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(credentials_path().unwrap())
            .expect("stat")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600, "credential file must be owner-only");
    }

    let loaded = load_credentials().expect("load");
    assert_eq!(loaded.api_key, "LLM_ROUNDTRIP_KEY");
    assert_eq!(loaded.access_token, "dca-roundtrip");

    let summary = usage_summary().expect("summary");
    assert!(summary.contains("snapshot"), "{summary}");
    assert!(summary.contains("12%"), "{summary}");
    assert!(!summary.contains("LLM_ROUNDTRIP_KEY"), "{summary}");

    clear_credentials().expect("clear");
    assert!(!has_cached_auth());
    assert!(usage_summary().is_none());
    restore_opt_in(previous);
}

#[test]
fn usage_summary_rejects_invalid_snapshot_values() {
    let (_sandbox, previous) = sandbox_with_opt_in();
    // Hostile snapshot: NaN/infinite/out-of-range percents, absurd duration,
    // control-char tier injection. None of it may render.
    let credentials = MuseCredentials {
        api_key: "LLM_SNAPSHOT_KEY".to_string(),
        access_token: "dca-snapshot".to_string(),
        base_url: EXPECTED_API_BASE_URL.to_string(),
        user_email: None,
        user_full_name: None,
        is_subs_active: true,
        minted_at_ms: 1,
        subs_usage: Some(SubsUsage {
            window_used_percent: Some(f64::NAN),
            window_duration_mins: Some(0),
            window_resets_at: None,
            weekly_used_percent: Some(101.0),
            weekly_resets_at: None,
            tier: Some("pro\x1b[2J\x07".to_string()),
        }),
    };
    save_credentials(&credentials).expect("save");
    let summary = usage_summary().expect("summary");
    assert!(summary.contains("quota unknown"), "{summary}");
    assert!(!summary.contains("NaN"), "{summary}");
    assert!(!summary.contains("101"), "{summary}");
    assert!(!summary.contains("\x1b"), "{summary}");
    assert!(!summary.contains("tier"), "{summary}");

    // Infinite percent is also rejected.
    let mut credentials = credentials;
    credentials.subs_usage = Some(SubsUsage {
        window_used_percent: Some(f64::INFINITY),
        window_duration_mins: Some(300),
        window_resets_at: None,
        weekly_used_percent: None,
        weekly_resets_at: None,
        tier: None,
    });
    save_credentials(&credentials).expect("save");
    let summary = usage_summary().expect("summary");
    assert!(summary.contains("quota unknown"), "{summary}");

    // Tier alone (no valid percent) still reports quota unknown.
    credentials.subs_usage = Some(SubsUsage {
        window_used_percent: None,
        window_duration_mins: None,
        window_resets_at: None,
        weekly_used_percent: None,
        weekly_resets_at: None,
        tier: Some("pro".to_string()),
    });
    save_credentials(&credentials).expect("save");
    let summary = usage_summary().expect("summary");
    assert!(summary.contains("quota unknown"), "{summary}");
    assert!(!summary.contains("tier pro"), "{summary}");
    restore_opt_in(previous);
}

#[path = "muse_tests/polling.rs"]
mod polling;
#[path = "muse_tests/refresh.rs"]
mod refresh;

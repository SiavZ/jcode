// Purpose: Build isolated OAuth storage and an HTTP test peer and verify serialized request ownership.
// Invariants: Drop borrowed inputs before inspecting encoded form and registration bytes and restore the temporary home on teardown.
// Outbound module/file tree:
// crates/jcode-base/src/mcp/oauth_part_01_tests.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/mcp/oauth.rs
// ├── crates/jcode-base/src/mcp/oauth/login.rs
// ├── crates/jcode-base/src/mcp/oauth_part_02_tests.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: jcode_env [test]
// ├── external: reqwest [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-base/src/mcp/oauth_part_01_tests.rs
// ├── crates/jcode-base/src/mcp/oauth_login_race_tests.rs
// ├── crates/jcode-base/src/mcp/oauth_part_02_tests.rs
// ├── crates/jcode-base/src/mcp/oauth_part_03_tests.rs
// ├── crates/jcode-base/src/mcp/oauth_part_04_tests.rs
// └── crates/jcode-base/src/mcp/oauth_tests.rs
use super::*;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[test]
fn serialized_token_form_does_not_borrow_secret_storage() {
    let form = vec![
        ("grant_type", "refresh_token".to_owned()),
        ("refresh_token", "dummy +&=界".to_owned()),
        ("client_id", "public-client".to_owned()),
        ("client_secret", "dummy-secret".to_owned()),
        ("resource", "https://example.invalid/mcp".to_owned()),
    ];
    let request = reqwest::Client::new()
        .post("https://example.invalid/token")
        .form(&form);
    drop(form);
    let request = request.build().unwrap();
    assert_eq!(
        request.body().unwrap().as_bytes().unwrap(),
        b"grant_type=refresh_token&refresh_token=dummy+%2B%26%3D%E7%95%8C&client_id=public-client&client_secret=dummy-secret&resource=https%3A%2F%2Fexample.invalid%2Fmcp"
    );
}

#[test]
fn borrowed_registration_preserves_legacy_bytes_and_owns_serialized_body() {
    for uri in [
        "",
        "http://127.0.0.1:12345/callback",
        "https://example.invalid/界?x=\"\\\n🦀",
    ] {
        let owned_uri = uri.to_owned();
        let expected = serde_json::to_vec(&json!({
            "client_name": "jcode",
            "client_uri": "https://github.com/1jehuang/jcode",
            "redirect_uris": [owned_uri],
            "grant_types": ["authorization_code", "refresh_token"],
            "response_types": ["code"],
            "token_endpoint_auth_method": "none"
        }))
        .unwrap();
        assert_eq!(
            serde_json::to_vec(&registration_request(&owned_uri)).unwrap(),
            expected
        );
        let builder = reqwest::Client::new()
            .post("https://example.invalid/register")
            .json(&registration_request(&owned_uri));
        drop(owned_uri);
        let request = builder.build().unwrap();
        assert_eq!(request.body().unwrap().as_bytes().unwrap(), expected);
        assert_eq!(
            request.headers()[reqwest::header::CONTENT_TYPE],
            "application/json"
        );
    }
}

// These tests serve real HTTP on ephemeral 127.0.0.1 sockets. No mocked client,
// copied OAuth implementation, external provider, browser executable or secrets.
struct Sandbox {
    _lock: std::sync::MutexGuard<'static, ()>,
    temp: tempfile::TempDir,
    saved: Option<std::ffi::OsString>,
}

impl Sandbox {
    fn new() -> Self {
        let lock = crate::storage::lock_test_env();
        let temp = tempfile::tempdir().unwrap();
        let saved = jcode_env::var_os("JCODE_HOME");
        crate::env::set_var("JCODE_HOME", temp.path());
        Self {
            _lock: lock,
            temp,
            saved,
        }
    }

    fn path(&self) -> PathBuf {
        self.temp.path().join(STORE_FILE)
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        if let Some(value) = &self.saved {
            crate::env::set_var("JCODE_HOME", value);
        } else {
            crate::env::remove_var("JCODE_HOME");
        }
    }
}

#[derive(Clone, Default)]
struct Options {
    no_challenge: bool,
    oidc_append_only: bool,
    wrong_resource: bool,
    wrong_issuer: bool,
    plain_pkce: bool,
    metadata_redirect: bool,
    token_redirect: bool,
    token_error: bool,
    invalid_token: bool,
    no_new_refresh_token: bool,
    same_access_token: bool,
    no_metadata: bool,
    delay_refresh: bool,
    refresh_barrier: Option<Arc<tokio::sync::Barrier>>,
    metadata_trailing_slash: bool,
    /// MCP 2025-03-26 server: no protected-resource metadata, the issuer is
    /// the origin and only `/.well-known/oauth-authorization-server` exists.
    legacy: bool,
    /// Protected-resource metadata names the origin, a parent of `/mcp`.
    parent_resource: bool,
    /// No dynamic registration. Clients must bring a configured client ID.
    no_registration: bool,
    /// Token endpoint reports Slack's `token_type: "user"`.
    user_token_type: bool,
}

#[derive(Default)]
struct State {
    requests: Vec<(String, String, String)>,
    registration_redirect: Option<String>,
    challenge: Option<String>,
    authorization_state: Option<String>,
    refresh_count: usize,
    code_exchanges: usize,
    accepted_refresh: String,
}

struct Fixture {
    origin: String,
    state: Arc<Mutex<State>>,
    server: tokio::task::JoinHandle<()>,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.server.abort();
    }
}

impl Fixture {
    async fn new(options: Options) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let state = Arc::new(Mutex::new(State {
            accepted_refresh: "refresh-0".to_string(),
            ..Default::default()
        }));
        let shared = state.clone();
        let base = origin.clone();
        let server = tokio::spawn(async move {
            let mut connections = tokio::task::JoinSet::new();
            loop {
                tokio::select! {
                    accepted = listener.accept() => {
                        let Ok((stream, _)) = accepted else { break };
                        let shared = shared.clone();
                        let base = base.clone();
                        let options = options.clone();
                        connections.spawn(async move {
                            serve(stream, &base, shared, options).await;
                        });
                    }
                    _ = connections.join_next(), if !connections.is_empty() => (),
                }
            }
        });
        Self {
            origin,
            state,
            server,
        }
    }

    fn resource(&self) -> String {
        format!("{}/mcp", self.origin)
    }

    fn entry(&self, expired: bool) -> StoredOAuth {
        StoredOAuth {
            client_id: "test-public-client".into(),
            token_endpoint: format!("{}/token", self.origin),
            access_token: Some("access-0".into()),
            refresh_token: Some("refresh-0".into()),
            expires_at: Some(now_secs() + if expired { -100 } else { 3600 }),
            resource: Some(self.resource()),
            ..Default::default()
        }
    }

    fn seed(&self, expired: bool) {
        seed(&self.resource(), self.entry(expired));
    }
}

fn seed(resource: &str, entry: StoredOAuth) {
    let path = store_path().unwrap();
    let file = open_store_lock(&path).unwrap();
    // Waits: a child another test is starting may hold a copy until its exec.
    file.lock().unwrap();
    let mut store = load_store_at(&path).unwrap();
    let key = canonical_resource(resource);
    store.servers.insert(key.clone(), entry);
    advance_generation(&mut store, &key).unwrap();
    save_store_at(&path, &store).unwrap();
}

async fn read_request(
    stream: &mut tokio::net::TcpStream,
) -> Option<(String, String, String, String)> {
    let mut bytes = Vec::new();
    let mut chunk = [0u8; 4096];
    let end = loop {
        let count = stream.read(&mut chunk).await.ok()?;
        if count == 0 {
            return None;
        }
        bytes.extend_from_slice(&chunk[..count]);
        if bytes.len() > MAX_JSON_BYTES {
            return None;
        }
        if let Some(end) = bytes.windows(4).position(|part| part == b"\r\n\r\n") {
            break end + 4;
        }
    };
    let header = String::from_utf8(bytes[..end].to_vec()).ok()?;
    let mut parts = header.lines().next()?.split_whitespace();
    let method = parts.next()?.to_string();
    let target = parts.next()?.to_string();
    let length = header
        .lines()
        .find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.eq_ignore_ascii_case("content-length")
                .then(|| value.trim().parse::<usize>().ok())
                .flatten()
        })
        .unwrap_or(0);
    if length > MAX_JSON_BYTES {
        return None;
    }
    while bytes.len() < end + length {
        let count = stream.read(&mut chunk).await.ok()?;
        if count == 0 {
            return None;
        }
        bytes.extend_from_slice(&chunk[..count]);
    }
    let body = String::from_utf8(bytes[end..end + length].to_vec()).ok()?;
    Some((method, target, header, body))
}

async fn serve(
    mut stream: tokio::net::TcpStream,
    origin: &str,
    shared: Arc<Mutex<State>>,
    options: Options,
) {
    let Some((method, target, headers, body)) = read_request(&mut stream).await else {
        return;
    };
    let response = {
        let mut state = shared.lock().unwrap();
        state
            .requests
            .push((method.clone(), target.clone(), body.clone()));
        route(
            origin, &method, &target, &headers, &body, &mut state, &options,
        )
    };
    if options.delay_refresh
        && method == "POST"
        && target == "/token"
        && body.contains("grant_type=refresh_token")
    {
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    if let Some(barrier) = options.refresh_barrier
        && method == "POST"
        && target == "/token"
        && body.contains("grant_type=refresh_token")
    {
        barrier.wait().await;
        barrier.wait().await;
    }
    let _ = stream.write_all(response.as_bytes()).await;
    let _ = stream.shutdown().await;
}

fn response(status: &str, headers: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n{headers}\r\n{body}",
        body.len()
    )
}

fn json_response(value: Value) -> String {
    response("200 OK", "", &value.to_string())
}

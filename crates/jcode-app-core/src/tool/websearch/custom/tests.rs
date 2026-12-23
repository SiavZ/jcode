// Purpose: Verify session proxy isolation, request encoding, JSON pointers and error redaction.
// Invariants: Use synthetic credentials and loopback servers and ensure redirects cannot forward search secrets.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/websearch/custom/tests.rs
// ├── crates/jcode-app-core/src/session_env.rs
// ├── crates/jcode-app-core/src/tool/session_http.rs
// ├── crates/jcode-app-core/src/tool/websearch/custom.rs
// ├── crates/jcode-app-core/src/tool/websearch/results.rs
// ├── crates/jcode-config-types/src/web_search.rs
// ├── external: base64 [test]
// ├── external: loopback [test]
// ├── external: reqwest [test]
// ├── external: serde_json [test]
// └── external: tokio [test]
use super::*;

fn custom_config() -> CustomWebSearchConfig {
    CustomWebSearchConfig {
        endpoint: "https://example.test/search?keep=yes&q=old".into(),
        count_param: Some("count".into()),
        ..Default::default()
    }
}

#[tokio::test]
async fn custom_search_uses_each_sessions_proxy_client() {
    use base64::Engine;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    for user in ["search-session-a", "search-session-b"] {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let expected = base64::engine::general_purpose::STANDARD.encode(format!("{user}:secret"));
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut received = Vec::new();
            loop {
                let mut bytes = [0; 4096];
                let count = stream.read(&mut bytes).await.unwrap();
                assert!(count > 0);
                received.extend_from_slice(&bytes[..count]);
                if received.windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            let request = String::from_utf8(received).unwrap();
            assert!(request.starts_with("GET http://search.example.test/search?"));
            assert!(request.contains("q=proxy+query"));
            assert!(
                request
                    .to_lowercase()
                    .contains(&format!("proxy-authorization: Basic {expected}").to_lowercase())
            );
            let body = r#"{"results":[{"title":"Session routed","url":"https://result.test","snippet":"ok"}]}"#;
            stream.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
        });
        crate::session_env::set_session_env(
            user,
            std::collections::HashMap::from([
                (
                    "HTTP_PROXY".into(),
                    format!("http://{user}:secret@{address}"),
                ),
                ("NO_PROXY".into(), String::new()),
            ]),
        )
        .unwrap();
        let client =
            crate::tool::session_http::client(user, crate::tool::session_http::Profile::Custom)
                .unwrap();
        let mut config = custom_config();
        config.endpoint = "http://search.example.test/search".into();
        let results = search_custom_with_client(&client, &config, "proxy query", 1)
            .await
            .unwrap();
        assert_eq!(results[0].title, "Session routed");
        server.await.unwrap();
        crate::session_env::remove_session_env(user);
    }
}

#[test]
fn custom_get_encodes_query_and_resolves_env_headers() {
    let mut config = custom_config();
    config.params.insert("format".into(), "json".into());
    config.headers.insert("authorization".into(), "old".into());
    config
        .header_env
        .insert("Authorization".into(), "SEARCH_TOKEN".into());
    let request = custom_request(&reqwest::Client::new(), &config, "rust & c++", 3, |name| {
        assert_eq!(name, "SEARCH_TOKEN");
        Some("Bearer secret".into())
    })
    .unwrap();
    assert_eq!(request.method(), reqwest::Method::GET);
    let pairs: std::collections::BTreeMap<_, _> = request.url().query_pairs().collect();
    assert_eq!(pairs["q"], "rust & c++");
    assert_eq!(pairs["count"], "3");
    assert_eq!(pairs["keep"], "yes");
    assert_eq!(
        request
            .url()
            .query_pairs()
            .filter(|(k, _)| k == "q")
            .count(),
        1
    );
    assert!(request.url().as_str().contains("%26"));
    assert_eq!(request.headers()["authorization"], "Bearer secret");
    assert!(request.headers()["authorization"].is_sensitive());
}

#[test]
fn custom_post_merges_body_and_optional_count() {
    let mut config = custom_config();
    config.method = CustomWebSearchMethod::Post;
    config.query_param = "search".into();
    config.count_param = None;
    config.body = json!({"search": "old", "options": {"safe": true}});
    let request = custom_request(&reqwest::Client::new(), &config, "new", 4, |_| None).unwrap();
    assert_eq!(request.method(), reqwest::Method::POST);
    let body: Value = serde_json::from_slice(request.body().unwrap().as_bytes().unwrap()).unwrap();
    assert_eq!(body, json!({"search": "new", "options": {"safe": true}}));
    config.count_param = Some("limit".into());
    config.params.insert("static".into(), "yes".into());
    let request = custom_request(&reqwest::Client::new(), &config, "new", 4, |_| None).unwrap();
    let body: Value = serde_json::from_slice(request.body().unwrap().as_bytes().unwrap()).unwrap();
    assert_eq!(body["limit"], json!(4));
    assert!(
        request
            .url()
            .query_pairs()
            .any(|(k, v)| k == "static" && v == "yes")
    );
}

#[test]
fn custom_maps_nested_and_escaped_pointers() {
    let mut config = custom_config();
    config.results_pointer = "/data/hits".into();
    config.url_pointer = "/link/href".into();
    config.title_pointer = "/a~1b/~0title".into();
    let body = json!({"data": {"hits": [
        {"link": {"href": ""}},
        {"link": {"href": "https://one.test"}, "a/b": {"~title": "One"}},
        {"link": {"href": "https://two.test"}, "snippet": "Two"}
    ]}});
    let results = parse_custom_results(&body, &config, 2).unwrap();
    assert_eq!(results.len(), 2);
    assert_eq!(results[0].title, "One");
    assert_eq!(results[1].title, "https://two.test");
    assert_eq!(results[1].snippet, "Two");
    assert_eq!(parse_custom_results(&body, &config, 0).unwrap().len(), 0);
    assert!(parse_custom_results(&json!({}), &config, 2).is_err());
    config.results_pointer.clear();
    config.url_pointer = "/url".into();
    let results = parse_custom_results(
        &json!([{ "url": 7 }, { "url": null }, { "url": " " }, { "url": "https://root.test" }]),
        &config,
        2,
    )
    .unwrap();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].url, "https://root.test");
}

#[test]
fn custom_validation_errors_do_not_expose_credentials() {
    let client = reqwest::Client::new();
    let mut config = custom_config();
    config.endpoint = "https://user:secret@example.test".into();
    let error = custom_request(&client, &config, "q", 1, |_| None)
        .unwrap_err()
        .to_string();
    assert!(error.contains("userinfo"));
    assert!(!error.contains("secret"));
    config = custom_config();
    config
        .headers
        .insert("authorization".into(), "secret\ninvalid".into());
    let error = custom_request(&client, &config, "q", 1, |_| None)
        .unwrap_err()
        .to_string();
    assert!(!error.contains("secret"));
    config.headers.clear();
    config
        .header_env
        .insert("authorization".into(), "SEARCH_TOKEN".into());
    assert!(custom_request(&client, &config, "q", 1, |_| None).is_err());
    config.header_env.clear();
    config.results_pointer = "/invalid~2escape".into();
    assert!(validate_custom(&config).is_err());
    config.results_pointer = "/results".into();
    config.body = json!([]);
    assert!(validate_custom(&config).is_err());
}

#[tokio::test]
async fn custom_local_http_and_redirect_safety() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    for redirect in [false, true] {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut received = Vec::new();
            loop {
                let mut buffer = [0; 1024];
                let n = stream.read(&mut buffer).await.unwrap();
                assert!(n > 0);
                received.extend_from_slice(&buffer[..n]);
                if received.windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            let request = String::from_utf8(received).unwrap();
            assert!(
                request.starts_with("GET /search?token=secret&count=2&q=rust+%26+json HTTP/1.1")
            );
            assert!(
                request
                    .to_ascii_lowercase()
                    .contains("authorization: bearer secret")
            );
            let body =
                r#"{"results":[{"title":"Rust","url":"https://rust.test","snippet":"JSON"}]}"#;
            let response = if redirect {
                format!(
                    "HTTP/1.1 302 Found\r\nLocation: http://{address}/leak\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                )
            } else {
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
            };
            stream.write_all(response.as_bytes()).await.unwrap();
            if redirect {
                assert!(
                    tokio::time::timeout(std::time::Duration::from_millis(200), listener.accept())
                        .await
                        .is_err()
                );
            }
        });
        let mut config = custom_config();
        config.endpoint = format!("http://{address}/search?token=secret");
        config
            .headers
            .insert("Authorization".into(), "Bearer secret".into());
        let result = search_custom(&config, "rust & json", 2).await;
        if redirect {
            let error = result.unwrap_err().to_string();
            assert!(error.contains("302"));
            assert!(!error.contains("secret"));
        } else {
            let results = result.unwrap();
            assert_eq!(results[0].title, "Rust");
            assert_eq!(results[0].snippet, "JSON");
        }
        server.await.unwrap();
    }
}

#[tokio::test]
async fn custom_transport_and_json_errors_hide_url_secrets() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let mut config = custom_config();
    config.endpoint = format!("http://{address}/secret-path?token=credential-sentinel");
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut bytes = [0; 4096];
        assert!(stream.read(&mut bytes).await.unwrap() > 0);
        stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 19\r\nConnection: close\r\n\r\ncredential-sentinel").await.unwrap();
    });
    let error = format!(
        "{:#}",
        search_custom(&config, "private-query", 1)
            .await
            .unwrap_err()
    );
    assert!(!error.contains("credential-sentinel"));
    assert!(!error.contains("secret-path"));
    assert!(!error.contains("private-query"));
    server.await.unwrap();
    let error = format!(
        "{:#}",
        search_custom(&config, "private-query", 1)
            .await
            .unwrap_err()
    );
    assert!(!error.contains("credential-sentinel"));
    assert!(!error.contains("secret-path"));
    assert!(!error.contains("private-query"));
}

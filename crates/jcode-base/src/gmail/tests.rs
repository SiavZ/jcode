// Purpose: Capture proxy requests, exercise error precedence and check backend capabilities and nested attachment parsing.
// Invariants: Use synthetic accounts and loopback responses, including absent and null proxy data.
// Outbound module/file tree:
// crates/jcode-base/src/gmail/tests.rs
// ├── crates/jcode-base/src/gmail.rs
// ├── crates/jcode-base/src/gmail/message_formatting.rs
// ├── crates/jcode-base/src/gmail/messages.rs
// ├── crates/jcode-base/src/gmail/transport.rs
// ├── external: reqwest [test]
// ├── external: serde_json [test]
// └── external: tokio [test]
use super::*;

fn cfg() -> ComposioConfig {
    ComposioConfig {
        api_key: "test-key".to_string(),
        base_url: COMPOSIO_DEFAULT_BASE.to_string(),
        connected_account_id: Some("ca_123".to_string()),
        user_id: Some("me".to_string()),
        auth_config_id: Some("ac_123".to_string()),
    }
}

// Explicit dummy credentials and a proxy-free client keep these tests entirely local.
async fn loopback_composio(
    status: u16,
    response: &str,
    path: &'static str,
    expected: Value,
) -> (GmailClient, ComposioConfig, tokio::task::JoinHandle<()>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut config = cfg();
    config.base_url = format!("http://{}/api/v3.1/", listener.local_addr().unwrap());
    let client = GmailClient {
        http: reqwest::Client::builder().no_proxy().build().unwrap(),
        backend: GmailBackend::Composio(config.clone()),
    };
    let response = response.to_owned();
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut request = Vec::new();
        let (headers_end, content_length) = loop {
            let mut buf = [0; 4096];
            let read = stream.read(&mut buf).await.unwrap();
            assert_ne!(read, 0);
            request.extend_from_slice(&buf[..read]);
            if let Some(end) = request.windows(4).position(|w| w == b"\r\n\r\n") {
                let headers = std::str::from_utf8(&request[..end]).unwrap();
                let length = headers
                    .lines()
                    .find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        name.eq_ignore_ascii_case("content-length")
                            .then(|| value.trim().parse::<usize>().unwrap())
                    })
                    .unwrap();
                break (end + 4, length);
            }
        };
        while request.len() < headers_end + content_length {
            let mut buf = [0; 4096];
            let read = stream.read(&mut buf).await.unwrap();
            assert_ne!(read, 0);
            request.extend_from_slice(&buf[..read]);
        }
        let headers = std::str::from_utf8(&request[..headers_end]).unwrap();
        assert_eq!(
            headers.lines().next().unwrap(),
            format!("POST {path} HTTP/1.1")
        );
        let headers = headers.to_ascii_lowercase();
        assert!(headers.contains("\r\nx-api-key: test-key\r\n"));
        assert!(headers.contains("\r\ncontent-type: application/json\r\n"));
        assert!(!headers.contains("authorization:"));
        assert_eq!(
            serde_json::from_slice::<Value>(&request[headers_end..headers_end + content_length])
                .unwrap(),
            expected
        );
        let response = format!(
            "HTTP/1.1 {status} Test\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}",
            response.len()
        );
        stream.write_all(response.as_bytes()).await.unwrap();
    });
    (client, config, server)
}

#[tokio::test]
async fn composio_loopback_proxy_data_variants_and_exact_requests() {
    let url = "https://gmail.invalid/messages?maxResults=10&q=a%20b";
    for (envelope, expected) in [
        (
            json!({"status":200,"data":{"messages":[{"id":"m1"}]}}),
            json!({"messages":[{"id":"m1"}]}),
        ),
        (
            json!({"data":[1, {"nested":true}]}),
            json!([1, {"nested":true}]),
        ),
        (json!({"data":"text","error":null}), json!("text")),
        (json!({"data":false}), json!(false)),
        (json!({"data":42}), json!(42)),
        (json!({"data":null}), Value::Null),
        (json!({"status":204}), Value::Null),
        (json!(null), Value::Null),
        (json!([]), Value::Null),
    ] {
        for body in [None, Some(json!({"nested":{"items":[1,2,3]}}))] {
            let method = if body.is_some() {
                reqwest::Method::POST
            } else {
                reqwest::Method::GET
            };
            let mut request = json!({"endpoint":url,"method":method.as_str(),"connected_account_id":"ca_123","user_id":"me"});
            if let Some(body) = &body {
                request["body"] = body.clone();
            }
            let (client, config, server) = loopback_composio(
                200,
                &envelope.to_string(),
                "/api/v3.1/tools/execute/proxy",
                request,
            )
            .await;
            let result = tokio::time::timeout(
                std::time::Duration::from_secs(5),
                client.request_composio(&config, method, url, body),
            )
            .await
            .unwrap();
            server.await.unwrap();
            assert_eq!(result.unwrap(), expected);
        }
    }
}

#[tokio::test]
async fn composio_loopback_proxy_errors_preserve_precedence() {
    for (status, response, expected) in [
        (
            503,
            "unavailable",
            "Composio proxy error 503 Service Unavailable: unavailable",
        ),
        (
            200,
            r#"{"status":404,"data":{"reason":"missing"},"error":"secondary"}"#,
            r#"Gmail API error 404 (via Composio): {"reason":"missing"}"#,
        ),
        (
            200,
            r#"{"status":400}"#,
            "Gmail API error 400 (via Composio): ",
        ),
        (
            200,
            r#"{"error":{"reason":"denied"}}"#,
            r#"Composio error: {"reason":"denied"}"#,
        ),
        (200, r#"{"error":false}"#, "Composio error: false"),
        (200, r#"{"error":""}"#, "Composio error: \"\""),
    ] {
        let (client, config, server) = loopback_composio(status, response, "/api/v3.1/tools/execute/proxy", json!({"endpoint":"https://gmail.invalid/labels","method":"GET","connected_account_id":"ca_123","user_id":"me"})).await;
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            client.request_composio(
                &config,
                reqwest::Method::GET,
                "https://gmail.invalid/labels",
                None,
            ),
        )
        .await
        .unwrap();
        server.await.unwrap();
        assert_eq!(result.unwrap_err().to_string(), expected);
    }
}

#[tokio::test]
async fn composio_loopback_create_link_exact_request() {
    let (client, config, server) = loopback_composio(
        200,
        r#"{"redirect_url":"https://example.invalid/consent","connected_account_id":"ca_dummy"}"#,
        "/api/v3.1/connected_accounts/link",
        json!({"auth_config_id":"ac_dummy","user_id":"dummy-user"}),
    )
    .await;
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        client.create_link(&config, "ac_dummy", "dummy-user"),
    )
    .await
    .unwrap();
    server.await.unwrap();
    let link = result.unwrap();
    assert_eq!(link.redirect_url, "https://example.invalid/consent");
    assert_eq!(link.connected_account_id, "ca_dummy");
}

#[test]
fn text_parts_accept_both_padding_modes_and_preserve_nested_fallback() {
    for (data, expected) in [
        ("aGk", Some("hi")),
        ("aGk=", Some("hi")),
        ("!", Some("child")),
        ("_w", None),
    ] {
        let message: Message = serde_json::from_value(json!({
            "id": "test",
            "payload": {
                "mimeType": "text/plain", "body": {"data": data},
                "parts": [{"mimeType": "text/plain", "body": {"data": "Y2hpbGQ"}}]
            }
        }))
        .unwrap();
        assert_eq!(message.body_text().as_deref(), expected, "{data}");
    }
}

#[test]
fn message_attachments_flatten_nested_parts() {
    let msg: Message = serde_json::from_value(json!({
        "id": "m1",
        "threadId": "t1",
        "payload": {
            "mimeType": "multipart/mixed",
            "filename": "",
            "parts": [
                {
                    "mimeType": "multipart/alternative",
                    "filename": "",
                    "parts": [
                        { "mimeType": "text/plain", "filename": "", "body": { "size": 10 } }
                    ]
                },
                {
                    "mimeType": "application/pdf",
                    "filename": "receipt.pdf",
                    "body": { "size": 2048, "attachmentId": "att-1" }
                },
                {
                    "mimeType": "image/png",
                    "filename": "photo.png",
                    "body": { "size": 3670016, "attachmentId": "att-2" }
                }
            ]
        }
    }))
    .unwrap();

    let attachments = msg.attachments();
    assert_eq!(attachments.len(), 2);
    assert_eq!(attachments[0].filename, "receipt.pdf");
    assert_eq!(attachments[0].attachment_id.as_deref(), Some("att-1"));
    assert_eq!(attachments[1].filename, "photo.png");

    let lines = format_attachment_lines(&attachments);
    assert!(lines.contains("receipt.pdf (application/pdf, 2.0 KB)"));
    assert!(lines.contains("photo.png (image/png, 3.5 MB)"));

    let full = format_message_full(&msg);
    assert!(full.contains("Attachments (2):"));
}

#[test]
fn message_without_attachments_formats_clean() {
    let msg: Message = serde_json::from_value(json!({
        "id": "m2",
        "threadId": "t2",
        "payload": { "mimeType": "text/plain", "filename": "", "body": { "size": 5 } }
    }))
    .unwrap();
    assert!(msg.attachments().is_empty());
    assert!(!format_message_full(&msg).contains("Attachments"));
}

#[test]
fn composio_proxy_payload_get_has_no_body() {
    let url = format!("{}/messages?maxResults=10", GMAIL_API_BASE);
    let payload = build_composio_proxy_payload(&cfg(), "GET", &url, None);
    assert_eq!(payload["endpoint"], url);
    assert_eq!(payload["method"], "GET");
    assert!(payload.get("body").is_none());
    assert_eq!(payload["connected_account_id"], "ca_123");
    assert_eq!(payload["user_id"], "me");
}

#[test]
fn composio_proxy_payload_post_includes_body() {
    let url = format!("{}/messages/send", GMAIL_API_BASE);
    let body = json!({ "raw": "abc" });
    let payload = build_composio_proxy_payload(&cfg(), "POST", &url, Some(body.clone()));
    assert_eq!(payload["method"], "POST");
    assert_eq!(payload["body"], body);
}

#[test]
fn composio_proxy_payload_omits_optional_account_fields() {
    let bare = ComposioConfig {
        api_key: "k".to_string(),
        base_url: COMPOSIO_DEFAULT_BASE.to_string(),
        connected_account_id: None,
        user_id: None,
        auth_config_id: None,
    };
    let payload = build_composio_proxy_payload(&bare, "GET", "http://x/y", None);
    assert!(payload.get("connected_account_id").is_none());
    assert!(payload.get("user_id").is_none());
}

#[test]
fn direct_backend_label_and_default() {
    let backend = GmailBackend::Direct;
    assert_eq!(backend.label(), "direct");
    let client = GmailClient::with_backend(GmailBackend::Direct);
    assert_eq!(client.backend_label(), "direct");
}

#[test]
fn composio_backend_is_configured_and_can_send() {
    let client = GmailClient::with_backend(GmailBackend::Composio(cfg()));
    assert_eq!(client.backend_label(), "composio");
    assert!(client.is_configured());
    // Composio connections request full Gmail scopes.
    assert!(client.can_send());
    assert!(client.can_delete());
}

#[test]
fn truncate_error_caps_length() {
    let short = truncate_error("  hi  ");
    assert_eq!(short, "hi");
    let long = "x".repeat(1000);
    let capped = truncate_error(&long);
    assert!(capped.len() <= 401 + 3); // 400 chars + ellipsis byte
    assert!(capped.ends_with('…'));
}

#[test]
fn needs_connection_reflects_connected_account_presence() {
    // Composio without a connected account needs an interactive connect.
    let mut without = cfg();
    without.connected_account_id = None;
    let client = GmailClient::with_backend(GmailBackend::Composio(without));
    assert!(client.supports_connect());
    assert!(client.needs_connection());

    // With a connected account it is ready to make calls.
    let client = GmailClient::with_backend(GmailBackend::Composio(cfg()));
    assert!(!client.needs_connection());

    // Direct backend never needs a Composio connection and cannot connect.
    let direct = GmailClient::with_backend(GmailBackend::Direct);
    assert!(!direct.supports_connect());
    assert!(!direct.needs_connection());
}

#[test]
fn effective_user_id_defaults_to_default() {
    let mut c = cfg();
    c.user_id = None;
    assert_eq!(c.effective_user_id(), "default");
    c.user_id = Some("alice".to_string());
    assert_eq!(c.effective_user_id(), "alice");
}

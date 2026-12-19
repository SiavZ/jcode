// Purpose: Provide loopback decision servers and verify body sharing, model identity and answer shape.
// Invariants: Retries preserve request bytes and rejected model overrides cannot cause fallback to a different model.
// Outbound module/file tree:
// crates/jcode-base/src/jev/tests.rs
// ├── crates/jcode-base/src/jev.rs
// ├── crates/jcode-base/src/jev/route_resolution.rs
// ├── crates/jcode-base/src/jev/transport.rs
// ├── external: bytes [test]
// ├── external: loopback TCP [test]
// ├── external: reqwest [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-base/src/jev/tests.rs
// ├── crates/jcode-base/src/jev.rs
// ├── crates/jcode-base/src/jev/route_tests.rs
// ├── crates/jcode-base/src/jev/transport_tests.rs
// └── crates/jcode-base/src/jev/voice_tests.rs
use super::*;
use std::io::{Read, Write};

pub(super) fn questions() -> Map<String, Value> {
    json!({"m0": {"type": "noul", "instructions": "Is this memory relevant?", "criteria": {"true": "Useful", "false": "Irrelevant"}}})
            .as_object().unwrap().clone()
}

pub(super) fn response() -> Value {
    json!({"answers": {"m0": {"type": "noul", "noul": 0.91}}, "usage": {"input_tokens": 123, "output_tokens": 4}})
}

pub(super) fn browser_questions() -> Map<String, Value> {
    json!({"action": {"type": "choice", "instructions": "Choose the next browser action", "criteria": {"click": "Click the button", "stop": "Return control"}}})
            .as_object().unwrap().clone()
}

#[test]
fn request_uses_decisions_not_chat_and_preserves_provider_models() {
    for provider in [
        JevProvider::OpenRouter,
        JevProvider::TypeSafe,
        JevProvider::Aimlapi,
        JevProvider::Jcode,
    ] {
        let body: Value = serde_json::from_slice(
            &request_body(provider, json!({"memory": "example"}), &questions()).unwrap(),
        )
        .unwrap();
        assert_eq!(body["model"], provider.model());
        assert_eq!(body["questions"], Value::Object(questions()));
        assert!(body.get("messages").is_none());
    }
}

#[test]
fn request_bounds_and_gateway_contract_are_checked_before_network() {
    assert!(
        request_body(
            JevProvider::OpenRouter,
            json!("x".repeat(MAX_REQUEST_BYTES)),
            &questions()
        )
        .is_err()
    );
    assert!(request_body(JevProvider::OpenRouter, Value::Null, &questions()).is_err());
    assert!(request_body(JevProvider::OpenRouter, json!("state"), &Map::new()).is_err());
    let many = (0..25)
        .map(|i| (format!("m{i}"), questions()["m0"].clone()))
        .collect();
    assert!(request_body(JevProvider::Jcode, json!("state"), &many).is_err());
    let choice = json!({"pick": {"type": "choice", "instructions": "Pick", "criteria": {"a": "A", "b": "B"}}}).as_object().unwrap().clone();
    assert!(request_body(JevProvider::OpenRouter, json!("state"), &choice).is_ok());
    assert!(request_body(JevProvider::Jcode, json!("state"), &choice).is_err());
    let mut missing_criteria = questions();
    missing_criteria
        .get_mut("m0")
        .unwrap()
        .as_object_mut()
        .unwrap()
        .remove("criteria");
    assert!(request_body(JevProvider::Jcode, json!("state"), &missing_criteria).is_err());
}

#[test]
fn answers_must_match_questions_and_have_valid_noul_probabilities() {
    assert!(validate_answers(&response(), &questions()).is_ok());
    for value in [
        json!({}),
        json!({"answers": {}}),
        json!({"answers": {"other": {"type": "noul", "noul": 0.9}}}),
        json!({"answers": {"m0": {"type": "choice", "noul": 0.9}}}),
        json!({"answers": {"m0": {"type": "noul", "noul": 1.1}}}),
    ] {
        assert!(validate_answers(&value, &questions()).is_err());
    }
}

// One listener can serve preflight + decision, and captures the exact wire
// requests without touching credentials, process environment, or real APIs.
pub(super) type MockReply = (u16, String, Vec<(String, String)>);

pub(super) fn mock_server(
    replies: Vec<MockReply>,
) -> (String, std::thread::JoinHandle<Vec<String>>) {
    let count = replies.len();
    let mut replies = replies.into_iter();
    mock_server_with(count, move |_| replies.next().unwrap())
}

/// Serve `count` requests, choosing each reply from the request itself, so
/// concurrent requests get correct replies whatever order they connect in.
pub(super) fn mock_server_with(
    count: usize,
    mut respond: impl FnMut(&str) -> MockReply + Send + 'static,
) -> (String, std::thread::JoinHandle<Vec<String>>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let worker = std::thread::spawn(move || {
        let mut requests = Vec::new();
        for _ in 0..count {
            let deadline = std::time::Instant::now() + Duration::from_secs(30);
            let mut stream = loop {
                match listener.accept() {
                    Ok((stream, _)) => break stream,
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        assert!(
                            std::time::Instant::now() < deadline,
                            "expected mock request"
                        );
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(error) => panic!("accept: {error}"),
                }
            };
            // On BSD/macOS an accepted socket inherits the listener's
            // non-blocking flag, so without this the timed read below
            // returns WouldBlock instead of waiting for the request.
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut bytes = Vec::new();
            let mut buffer = [0u8; 4096];
            loop {
                let n = stream.read(&mut buffer).unwrap();
                assert_ne!(n, 0);
                bytes.extend_from_slice(&buffer[..n]);
                if let Some(end) = bytes.windows(4).position(|part| part == b"\r\n\r\n") {
                    let headers = String::from_utf8_lossy(&bytes[..end]);
                    let len = headers
                        .lines()
                        .find_map(|line| {
                            let (key, value) = line.split_once(':')?;
                            key.eq_ignore_ascii_case("content-length")
                                .then(|| value.trim().parse::<usize>().unwrap())
                        })
                        .unwrap_or(0);
                    if bytes.len() >= end + 4 + len {
                        break;
                    }
                }
            }
            let request = String::from_utf8(bytes).unwrap();
            let (status, body, headers) = respond(&request);
            requests.push(request);
            let chunked = headers.iter().any(|(key, value)| {
                key.eq_ignore_ascii_case("transfer-encoding") && value == "chunked"
            });
            let extra: String = headers
                .into_iter()
                .map(|(k, v)| format!("{k}: {v}\r\n"))
                .collect();
            let (length_header, wire_body) = if chunked {
                (
                    String::new(),
                    format!("{:x}\r\n{body}\r\n0\r\n\r\n", body.len()),
                )
            } else {
                (format!("Content-Length: {}\r\n", body.len()), body)
            };
            let reply = format!(
                "HTTP/1.1 {status} Mock\r\nContent-Type: application/json\r\n{length_header}Connection: close\r\n{extra}\r\n{wire_body}"
            );
            // A bounded client may close early on an oversized response.
            let _ = stream.write_all(reply.as_bytes());
        }
        requests
    });
    (base, worker)
}

pub(super) fn mock_client(base: &str, provider: JevProvider) -> JevClient {
    JevClient {
        client: client_builder().no_proxy().build().unwrap(),
        hedge_clients: VOICE_HEDGE_DELAYS
            .iter()
            .map(|_| client_builder().no_proxy().build().unwrap())
            .collect(),
        purpose: JevPurpose::Memory,
        provider,
        model_id: provider.model().to_string(),
        api_key: "test-route-secret".into(),
        endpoint: format!("{base}/v1/decisions"),
        me_endpoint: (provider == JevProvider::Jcode).then(|| format!("{base}/v1/me")),
    }
}

#[test]
fn retry_and_hedge_transport_bodies_share_the_original_allocation() {
    let original = vec![b'x'; 64 * 1024];
    let original_ptr = original.as_ptr();
    let wire = bytes::Bytes::from(original);
    assert_eq!(wire.as_ptr(), original_ptr);
    let attempts: Vec<_> = (0..16).map(|_| reqwest::Body::from(wire.clone())).collect();
    for attempt in &attempts {
        let payload = attempt.as_bytes().unwrap();
        assert_eq!(payload.as_ptr(), original_ptr);
        assert_eq!(payload.len(), 64 * 1024);
    }
    drop(wire);
    assert!(
        attempts
            .iter()
            .all(|attempt| { attempt.as_bytes().unwrap().iter().all(|byte| *byte == b'x') })
    );
}

#[tokio::test]
async fn shared_retry_body_preserves_every_large_request_byte() {
    let (base, worker) = mock_server(vec![
        (503, "overloaded".into(), vec![]),
        (529, "overloaded".into(), vec![]),
        (200, response().to_string(), vec![]),
    ]);
    let client = mock_client(&base, JevProvider::OpenRouter);
    let original = request_body(
        JevProvider::OpenRouter,
        json!({"memory": "界\n🦀".repeat(8_000)}),
        &questions(),
    )
    .unwrap();
    assert!(original.len() > 64 * 1024);
    assert!(original.len() <= MAX_REQUEST_BYTES);
    let result = client
        .send(&client.endpoint, original.clone())
        .await
        .unwrap();
    assert!(validate_answers(&result, &questions()).is_ok());
    let requests = worker.join().unwrap();
    assert_eq!(requests.len(), 3);
    for request in requests {
        let (headers, body) = request.split_once("\r\n\r\n").unwrap();
        assert_eq!(body.as_bytes(), original);
        assert!(
            headers
                .to_ascii_lowercase()
                .contains("authorization: bearer test-route-secret")
        );
        assert!(headers.contains("Jcode Memory"));
    }
}

#[test]
fn model_override_precedence_and_provider_defaults() {
    assert_eq!(
        resolve_model_override(Some(" custom/model ".into()), Some("config/model".into())),
        Some("custom/model".into())
    );
    assert_eq!(
        resolve_model_override(None, Some(" config/model ".into())),
        Some("config/model".into())
    );
    assert_eq!(resolve_model_override(None, None), None);
    assert_eq!(
        resolve_model_override(Some(" ".into()), Some("config/model".into())),
        None
    );
    assert_eq!(JevProvider::OpenRouter.model(), "typesafe/jev-1.13");
    assert_eq!(JevProvider::Jcode.model(), "typesafe/jev-1.13");
    assert_eq!(JevProvider::TypeSafe.model(), "jev-latest");
    assert_eq!(JevProvider::Aimlapi.model(), "typesafe/jev");
}

#[test]
fn request_body_uses_explicit_model_override() {
    let body = request_body_with_model(
        JevPurpose::Memory,
        JevProvider::OpenRouter,
        "typesafe/jev-1.14",
        json!("query"),
        &questions(),
    )
    .unwrap();
    let body: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(body["model"], "typesafe/jev-1.14");
}

#[tokio::test]
async fn client_reports_and_sends_the_same_configured_model() {
    let (base, worker) = mock_server(vec![(200, response().to_string(), vec![])]);
    let mut client = mock_client(&base, JevProvider::OpenRouter);
    client.model_id = "typesafe/jev-1.14".into();
    assert_eq!(client.model_id(), "typesafe/jev-1.14");
    client.evaluate(json!("query"), questions()).await.unwrap();
    let requests = worker.join().unwrap();
    let body: Value = serde_json::from_str(requests[0].split_once("\r\n\r\n").unwrap().1).unwrap();
    assert_eq!(body["model"], client.model_id());
}

#[tokio::test]
async fn rejected_model_returns_bounded_error_without_fallback() {
    let (base, worker) = mock_server(vec![(400, "unsupported model".into(), vec![])]);
    let mut client = mock_client(&base, JevProvider::OpenRouter);
    client.model_id = "typesafe/jev-1.14".into();
    let error = client
        .evaluate(json!("query"), questions())
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("typesafe/jev-1.14"));
    assert!(error.contains("HTTP 400"));
    assert!(error.contains("Decisions endpoint"));
    assert_eq!(worker.join().unwrap().len(), 1);
}

/// Serve every connection on its own thread. Connection `n` waits
/// `delays[n]` before replying, so a slow primary can overlap a hedge.
pub(super) fn concurrent_mock(
    delays: Vec<(Duration, u16)>,
) -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let seen = std::sync::Arc::new(AtomicUsize::new(0));
    let counter = seen.clone();
    std::thread::spawn(move || {
        for (index, stream) in listener.incoming().enumerate() {
            let Ok(mut stream) = stream else { return };
            let Some(&(delay, status)) = delays.get(index) else {
                return;
            };
            counter.fetch_add(1, Ordering::SeqCst);
            std::thread::spawn(move || {
                let mut bytes = Vec::new();
                let mut buffer = [0u8; 4096];
                while !bytes.windows(4).any(|part| part == b"\r\n\r\n") {
                    let n = stream.read(&mut buffer).unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    bytes.extend_from_slice(&buffer[..n]);
                }
                std::thread::sleep(delay);
                let body = response().to_string();
                let _ = stream.write_all(format!("HTTP/1.1 {status} Mock\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes());
            });
        }
    });
    (base, seen)
}
